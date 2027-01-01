//! Who may reach a page, as extractors: a handler that takes [`Admin`] cannot
//! run for anyone else. A signed-out browser is sent to the login page.
use axum::{
    extract::FromRequestParts,
    http::{request::Parts, StatusCode},
};
use loco_rs::{controller::ErrorDetail, prelude::*};

use crate::models::{assignments, classes, users, UserRole};

/// Refuses a signed-in user who lacks permission.
///
/// # Errors
/// Always: a `403 Forbidden` carrying `message`.
pub fn forbidden<T>(message: &str) -> Result<T> {
    Err(Error::CustomError(
        StatusCode::FORBIDDEN,
        ErrorDetail::new("forbidden", message),
    ))
}

/// Refuses a change that clashes with what is already there.
///
/// # Errors
/// Always: a `409 Conflict` carrying `message`.
pub fn conflict<T>(message: &str) -> Result<T> {
    Err(Error::CustomError(
        StatusCode::CONFLICT,
        ErrorDetail::new("conflict", message),
    ))
}

/// The signed-in user, if `allowed` says they may proceed.
async fn require(
    parts: &mut Parts,
    ctx: &AppContext,
    allowed: impl Fn(&users::Model) -> bool + Send,
    message: &str,
) -> std::result::Result<users::Model, Response> {
    let CurrentUser(user) =
        <CurrentUser<users::Model> as FromRequestParts<AppContext>>::from_request_parts(parts, ctx)
            .await?;
    if allowed(&user) {
        Ok(user)
    } else {
        Err(forbidden::<()>(message).into_response())
    }
}

/// The signed-in admin.
pub struct Admin(pub users::Model);

impl FromRequestParts<AppContext> for Admin {
    type Rejection = Response;

    async fn from_request_parts(
        parts: &mut Parts,
        ctx: &AppContext,
    ) -> std::result::Result<Self, Response> {
        let user = require(parts, ctx, users::Model::is_admin, "admins only").await?;
        Ok(Self(user))
    }
}

/// The signed-in admin, instructor or TA.
pub struct Staff(pub users::Model);

impl FromRequestParts<AppContext> for Staff {
    type Rejection = Response;

    async fn from_request_parts(
        parts: &mut Parts,
        ctx: &AppContext,
    ) -> std::result::Result<Self, Response> {
        let allowed = |user: &users::Model| user.role != UserRole::Student;
        Ok(Self(require(parts, ctx, allowed, "staff only").await?))
    }
}

/// The signed-in admin or instructor. Which classes they may change is a
/// separate question: see [`managed_class`].
pub struct Teacher(pub users::Model);

impl FromRequestParts<AppContext> for Teacher {
    type Rejection = Response;

    async fn from_request_parts(
        parts: &mut Parts,
        ctx: &AppContext,
    ) -> std::result::Result<Self, Response> {
        let message = "instructors and admins only";
        let user = require(parts, ctx, users::Model::can_teach, message).await?;
        Ok(Self(user))
    }
}

/// The signed-in instructor, for what is theirs alone and not an admin's.
pub struct Instructor(pub users::Model);

impl FromRequestParts<AppContext> for Instructor {
    type Rejection = Response;

    async fn from_request_parts(
        parts: &mut Parts,
        ctx: &AppContext,
    ) -> std::result::Result<Self, Response> {
        let allowed = |user: &users::Model| user.role == UserRole::Instructor;
        Ok(Self(
            require(parts, ctx, allowed, "instructors only").await?,
        ))
    }
}

/// The signed-in student.
pub struct Student(pub users::Model);

impl FromRequestParts<AppContext> for Student {
    type Rejection = Response;

    async fn from_request_parts(
        parts: &mut Parts,
        ctx: &AppContext,
    ) -> std::result::Result<Self, Response> {
        let allowed = |user: &users::Model| user.role == UserRole::Student;
        Ok(Self(require(parts, ctx, allowed, "students only").await?))
    }
}

/// The class, if `user` may change it.
///
/// # Errors
/// `404` when there is no such class, `403` when it is someone else's.
pub async fn managed_class(
    ctx: &AppContext,
    user: &users::Model,
    pid: Uuid,
) -> Result<classes::Model> {
    let class = classes::Model::find_by_pid(&ctx.db, pid).await?;
    if class.is_managed_by(user) {
        Ok(class)
    } else {
        forbidden("only the class owner can manage it")
    }
}

/// The assignment and its class, if `user` may change them.
///
/// # Errors
/// `404` when there is no such assignment, `403` when it is someone else's.
pub async fn managed_assignment(
    ctx: &AppContext,
    user: &users::Model,
    pid: Uuid,
) -> Result<(classes::Model, assignments::Model)> {
    let assignment = assignments::Model::find_by_pid(&ctx.db, pid).await?;
    let class = classes::Entity::find_by_id(assignment.class_id)
        .one(&ctx.db)
        .await?
        .ok_or(Error::NotFound)?;
    if class.is_managed_by(user) {
        Ok((class, assignment))
    } else {
        forbidden("only the class owner can manage its assignments")
    }
}
