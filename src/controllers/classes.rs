//! The JSON API for classes.
use axum::http::StatusCode;
use loco_rs::prelude::*;

use super::{files, guards::forbidden};
use crate::{
    dtos::{
        classes::{ClassDto, SaveClass},
        common::Page,
    },
    models::{
        classes::{ClassParams, Column, Entity, Model},
        users,
    },
};

impl From<&SaveClass> for ClassParams {
    fn from(params: &SaveClass) -> Self {
        Self {
            title: params.title.clone(),
            description: params.description.clone(),
            term: params.term.clone(),
        }
    }
}

/// Decides who owns the class being saved. Only an admin may choose someone
/// other than `default`, and only someone who can teach.
async fn resolve_owner(
    ctx: &AppContext,
    user: &users::Model,
    requested: Option<Uuid>,
    default: i64,
) -> Result<i64> {
    let Some(pid) = requested else {
        return Ok(default);
    };
    let owner = users::Entity::find()
        .filter(users::users::Column::Pid.eq(pid))
        .one(&ctx.db)
        .await?;
    match owner {
        // Sending back the owner it already has is not a change.
        Some(owner) if owner.id == default => Ok(default),
        _ if !user.is_admin() => forbidden("only an admin can choose the class owner"),
        Some(owner) if owner.can_teach() => Ok(owner.id),
        _ => bad_request("the class owner must be an instructor or admin"),
    }
}

async fn to_dto(ctx: &AppContext, class: Model) -> Result<ClassDto> {
    let owners = users::Model::pids(&ctx.db, [class.owner_id]).await?;
    let owner = owners.get(&class.owner_id).copied();
    Ok(ClassDto::new(class, owner))
}

#[debug_handler]
async fn list(
    auth: auth::JWTWithUser<users::Model>,
    State(ctx): State<AppContext>,
    Query(pagination): Query<query::PaginationQuery>,
) -> Result<Response> {
    let classes = Entity::visible_to(&auth.user).order_by_asc(Column::Id);
    let res = query::paginate(&ctx.db, classes, None, &pagination).await?;
    let owners = users::Model::pids(&ctx.db, res.page.iter().map(|class| class.owner_id)).await?;
    let items = res
        .page
        .into_iter()
        .map(|class| {
            let owner = owners.get(&class.owner_id).copied();
            ClassDto::new(class, owner)
        })
        .collect();
    format::json(Page::new(&res.meta, items))
}

#[debug_handler]
async fn get_one(
    auth: auth::JWTWithUser<users::Model>,
    State(ctx): State<AppContext>,
    Path(pid): Path<Uuid>,
) -> Result<Response> {
    let class = find_visible(&ctx, &auth.user, pid).await?;
    format::json(to_dto(&ctx, class).await?)
}

#[debug_handler]
async fn create(
    auth: auth::JWTWithUser<users::Model>,
    State(ctx): State<AppContext>,
    Json(params): Json<SaveClass>,
) -> Result<Response> {
    let user = auth.user;
    if !user.can_teach() {
        return forbidden("only instructors and admins can create classes");
    }
    let owner_id = resolve_owner(&ctx, &user, params.owner_id, user.id).await?;
    let class = Model::create(&ctx.db, &(&params).into(), owner_id, user.id).await?;
    let class = to_dto(&ctx, class).await?;
    Ok((StatusCode::CREATED, Json(class)).into_response())
}

#[debug_handler]
async fn update(
    auth: auth::JWTWithUser<users::Model>,
    State(ctx): State<AppContext>,
    Path(pid): Path<Uuid>,
    Json(params): Json<SaveClass>,
) -> Result<Response> {
    let user = auth.user;
    let class = find_visible(&ctx, &user, pid).await?;
    if !class.is_managed_by(&user) {
        return forbidden("only the class owner can change it");
    }
    let owner_id = resolve_owner(&ctx, &user, params.owner_id, class.owner_id).await?;
    let class = class
        .into_active_model()
        .update_and_transfer(&ctx.db, &(&params).into(), owner_id, user.id)
        .await?;
    format::json(to_dto(&ctx, class).await?)
}

/// Deletes the class with its roster, its assignments and all their files.
#[debug_handler]
async fn remove(
    auth: auth::JWTWithUser<users::Model>,
    State(ctx): State<AppContext>,
    Path(pid): Path<Uuid>,
) -> Result<Response> {
    let class = find_visible(&ctx, &auth.user, pid).await?;
    if !class.is_managed_by(&auth.user) {
        return forbidden("only the class owner can delete it");
    }
    files::discard_all(&ctx, class.delete_with_files(&ctx.db).await?).await;
    Ok(StatusCode::NO_CONTENT.into_response())
}

/// A class the user cannot see is reported as missing, so its existence does
/// not leak.
async fn find_visible(ctx: &AppContext, user: &users::Model, pid: Uuid) -> Result<Model> {
    Entity::visible_to(user)
        .filter(Column::Pid.eq(pid))
        .one(&ctx.db)
        .await?
        .ok_or(Error::NotFound)
}

pub fn routes() -> Routes {
    Routes::new()
        .prefix("/api/classes")
        .add("/", get(list))
        .add("/", post(create))
        .add("/{pid}", get(get_one))
        .add("/{pid}", put(update))
        .add("/{pid}", delete(remove))
}
