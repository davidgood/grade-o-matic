//! The JSON API for who is in a class.
use axum::http::StatusCode;
use loco_rs::prelude::*;
use sea_orm::QueryOrder;
use serde::Deserialize;

use super::guards::{conflict, forbidden, managed_class};
use crate::{
    dtos::{
        class_memberships::{ChangeClassMembership, ClassMembershipDto, CreateClassMembership},
        common::Page,
    },
    models::{
        ClassMembershipRole,
        class_memberships::{Column, Entity, Model},
        classes, users,
    },
};

#[derive(Debug, Default, Deserialize)]
struct Filter {
    class_id: Option<Uuid>,
    user_id: Option<Uuid>,
}

fn parse_role(name: &str, member: &users::Model) -> Result<ClassMembershipRole> {
    match ClassMembershipRole::parse(name) {
        Some(role) if role.suits(member.role) => Ok(role),
        Some(_) => bad_request("this account cannot have that role in a class"),
        None => bad_request("role must be student or ta"),
    }
}

/// Everyone's memberships for an admin; otherwise those in the caller's own
/// classes, and the caller's own.
#[debug_handler]
async fn list(
    auth: auth::JWTWithUser<users::Model>,
    State(ctx): State<AppContext>,
    Query(filter): Query<Filter>,
    Query(pagination): Query<query::PaginationQuery>,
) -> Result<Response> {
    let mut memberships = Entity::visible_to(&auth.user).order_by_asc(Column::Id);
    // An id that does not exist matches nothing.
    if let Some(pid) = filter.class_id {
        let ids = classes::Model::ids_of(pid);
        memberships = memberships.filter(Column::ClassId.in_subquery(ids));
    }
    if let Some(pid) = filter.user_id {
        memberships = memberships.filter(Column::UserId.in_subquery(users::Model::ids_of(pid)));
    }
    let res = query::paginate(&ctx.db, memberships, None, &pagination).await?;
    let classes = classes::Model::pids(&ctx.db, res.page.iter().map(|m| m.class_id)).await?;
    let members = users::Model::pids(&ctx.db, res.page.iter().map(|m| m.user_id)).await?;
    let items = res
        .page
        .iter()
        .filter_map(|membership| {
            let class = classes.get(&membership.class_id)?;
            let member = members.get(&membership.user_id)?;
            Some(ClassMembershipDto::new(membership, *class, *member))
        })
        .collect();
    format::json(Page::new(&res.meta, items))
}

/// The membership with its class and member. Reported as missing to anyone who
/// may not see it.
async fn find(
    ctx: &AppContext,
    user: &users::Model,
    pid: Uuid,
) -> Result<(Model, classes::Model, users::Model)> {
    let membership = Entity::visible_to(user)
        .filter(Column::Pid.eq(pid))
        .one(&ctx.db)
        .await?
        .ok_or(Error::NotFound)?;
    let class = classes::Entity::find_by_id(membership.class_id).one(&ctx.db);
    let class = class.await?.ok_or(Error::NotFound)?;
    let member = users::Entity::find_by_id(membership.user_id).one(&ctx.db);
    let member = member.await?.ok_or(Error::NotFound)?;
    Ok((membership, class, member))
}

#[debug_handler]
async fn get_one(
    auth: auth::JWTWithUser<users::Model>,
    State(ctx): State<AppContext>,
    Path(pid): Path<Uuid>,
) -> Result<Response> {
    let (membership, class, member) = find(&ctx, &auth.user, pid).await?;
    format::json(ClassMembershipDto::new(&membership, class.pid, member.pid))
}

#[debug_handler]
async fn create(
    auth: auth::JWTWithUser<users::Model>,
    State(ctx): State<AppContext>,
    Json(body): Json<CreateClassMembership>,
) -> Result<Response> {
    let class = managed_class(&ctx, &auth.user, body.class_id).await?;
    let member = users::Entity::visible_to(&auth.user)
        .filter(users::users::Column::Pid.eq(body.user_id))
        .one(&ctx.db)
        .await?;
    let Some(member) = member else {
        return bad_request("there is no such student or TA");
    };
    let role = parse_role(&body.role, &member)?;
    match Model::enroll(&ctx.db, class.id, member.id, role).await {
        Ok(membership) => {
            let dto = ClassMembershipDto::new(&membership, class.pid, member.pid);
            Ok((StatusCode::CREATED, Json(dto)).into_response())
        }
        Err(ModelError::EntityAlreadyExists) => conflict("they are already in this class"),
        Err(err) => Err(err.into()),
    }
}

#[debug_handler]
async fn update(
    auth: auth::JWTWithUser<users::Model>,
    State(ctx): State<AppContext>,
    Path(pid): Path<Uuid>,
    Json(body): Json<ChangeClassMembership>,
) -> Result<Response> {
    let (membership, class, member) = find(&ctx, &auth.user, pid).await?;
    if !class.is_managed_by(&auth.user) {
        return forbidden("only the class owner can change its roster");
    }
    let role = parse_role(&body.role, &member)?;
    let membership = membership
        .into_active_model()
        .change_role(&ctx.db, role)
        .await?;
    format::json(ClassMembershipDto::new(&membership, class.pid, member.pid))
}

#[debug_handler]
async fn remove(
    auth: auth::JWTWithUser<users::Model>,
    State(ctx): State<AppContext>,
    Path(pid): Path<Uuid>,
) -> Result<Response> {
    let (membership, class, _) = find(&ctx, &auth.user, pid).await?;
    if !class.is_managed_by(&auth.user) {
        return forbidden("only the class owner can change its roster");
    }
    membership.delete(&ctx.db).await?;
    Ok(StatusCode::NO_CONTENT.into_response())
}

pub fn routes() -> Routes {
    Routes::new()
        .prefix("/api/class-memberships")
        .add("/", get(list))
        .add("/", post(create))
        .add("/{pid}", get(get_one))
        .add("/{pid}", put(update))
        .add("/{pid}", delete(remove))
}
