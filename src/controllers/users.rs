//! The JSON API for accounts. Admins manage them; instructors can look up the
//! students and TAs they may add to a class.
use axum::http::StatusCode;
use loco_rs::{auth::session_store, prelude::*};
use sea_orm::QueryOrder;
use serde::Deserialize;

use super::guards::{conflict, forbidden};
use crate::{
    dtos::{
        common::Page,
        users::{CreateUser, UpdateUser, UserDto},
    },
    models::{
        users::{self, users::Column, CreateUserParams, Entity, MIN_PASSWORD_LENGTH},
        UserRole,
    },
};

#[derive(Debug, Deserialize)]
struct Filter {
    username: Option<String>,
    email: Option<String>,
}

fn require_admin(user: &users::Model) -> Result<()> {
    if user.is_admin() {
        Ok(())
    } else {
        forbidden("admins only")
    }
}

async fn find(ctx: &AppContext, user: &users::Model, pid: Uuid) -> Result<users::Model> {
    if !user.can_teach() {
        return forbidden("instructors and admins only");
    }
    Entity::visible_to(user)
        .filter(Column::Pid.eq(pid))
        .one(&ctx.db)
        .await?
        .ok_or(Error::NotFound)
}

#[debug_handler]
async fn list(
    auth: auth::JWTWithUser<users::Model>,
    State(ctx): State<AppContext>,
    Query(filter): Query<Filter>,
    Query(pagination): Query<query::PaginationQuery>,
) -> Result<Response> {
    if !auth.user.can_teach() {
        return forbidden("instructors and admins only");
    }
    let mut accounts = Entity::visible_to(&auth.user).order_by_asc(Column::Id);
    if let Some(username) = filter.username {
        accounts = accounts.filter(Column::Username.eq(username));
    }
    if let Some(email) = filter.email {
        accounts = accounts.filter(Column::Email.eq(email));
    }
    let res = query::paginate(&ctx.db, accounts, None, &pagination).await?;
    format::json(Page::<UserDto>::from_query(res))
}

#[debug_handler]
async fn get_one(
    auth: auth::JWTWithUser<users::Model>,
    State(ctx): State<AppContext>,
    Path(pid): Path<Uuid>,
) -> Result<Response> {
    format::json(UserDto::from(find(&ctx, &auth.user, pid).await?))
}

#[debug_handler]
async fn create(
    auth: auth::JWTWithUser<users::Model>,
    State(ctx): State<AppContext>,
    Json(body): Json<CreateUser>,
) -> Result<Response> {
    require_admin(&auth.user)?;
    let Some(role) = UserRole::parse(&body.role) else {
        return bad_request("role must be admin, instructor, ta or student");
    };
    if body.password.chars().count() < MIN_PASSWORD_LENGTH {
        return bad_request("the password must be at least 8 characters long");
    }
    let username = body.username.trim();
    let params = CreateUserParams {
        username: Some(username.to_string()),
        email: body.email.trim().to_string(),
        password: body.password,
        name: username.to_string(),
        role,
    };
    match users::Model::create_account(&ctx.db, &params).await {
        Ok(user) => {
            tracing::info!(admin = %auth.user.pid, user = %user.pid, role = body.role, "admin created an account");
            Ok((StatusCode::CREATED, Json(UserDto::from(user))).into_response())
        }
        Err(ModelError::EntityAlreadyExists) => conflict("that username or email is in use"),
        Err(err) => Err(err.into()),
    }
}

#[debug_handler]
async fn update(
    auth: auth::JWTWithUser<users::Model>,
    State(ctx): State<AppContext>,
    Path(pid): Path<Uuid>,
    Json(body): Json<UpdateUser>,
) -> Result<Response> {
    require_admin(&auth.user)?;
    let user = find(&ctx, &auth.user, pid).await?.into_active_model();
    let (username, email) = (body.username.trim(), body.email.trim());
    match user.rename(&ctx.db, username, email).await {
        Ok(user) => format::json(UserDto::from(user)),
        Err(ModelError::EntityAlreadyExists) => conflict("that username or email is in use"),
        Err(err) => Err(err.into()),
    }
}

#[debug_handler]
async fn remove(
    auth: auth::JWTWithUser<users::Model>,
    State(ctx): State<AppContext>,
    Path(pid): Path<Uuid>,
) -> Result<Response> {
    require_admin(&auth.user)?;
    if pid == auth.user.pid {
        return bad_request("you cannot delete your own account");
    }
    let user = find(&ctx, &auth.user, pid).await?;
    match user.remove(&ctx.db).await {
        Ok(()) => {
            session_store::sign_out_everywhere(&ctx, &pid.to_string()).await?;
            tracing::info!(admin = %auth.user.pid, user = %pid, "admin deleted an account");
            Ok(StatusCode::NO_CONTENT.into_response())
        }
        Err(ModelError::EntityAlreadyExists) => {
            conflict("this account still owns classes or has uploaded files")
        }
        Err(err) => Err(err.into()),
    }
}

pub fn routes() -> Routes {
    Routes::new()
        .prefix("/api/users")
        .add("/", get(list))
        .add("/", post(create))
        .add("/{pid}", get(get_one))
        .add("/{pid}", put(update))
        .add("/{pid}", delete(remove))
}
