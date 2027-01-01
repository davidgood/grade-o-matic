//! Account provisioning by admins.
use loco_rs::prelude::*;
use serde::Deserialize;

use super::guards::Admin;
use crate::{
    models::{
        UserRole,
        users::{self, CreateUserParams, MIN_PASSWORD_LENGTH},
    },
    views::layout::{invalid, page},
};

#[derive(Debug, Deserialize)]
struct CreateUserForm {
    username: String,
    email: String,
    role: String,
    password: String,
}

fn form_page(
    v: &TeraView,
    admin: &users::Model,
    form: Option<&CreateUserForm>,
    error: &str,
    success: &str,
) -> Result<Response> {
    page(
        v,
        admin,
        "admin/users_new.html",
        "Create User Account",
        data!({
            "username": form.map_or("", |form| &form.username),
            "email": form.map_or("", |form| &form.email),
            "role": form.map_or("student", |form| &form.role),
            "error": error,
            "success": success,
        }),
    )
}

#[debug_handler]
async fn new(
    Admin(admin): Admin,
    State(_ctx): State<AppContext>,
    ViewEngine(v): ViewEngine<TeraView>,
) -> Result<Response> {
    form_page(&v, &admin, None, "", "")
}

#[debug_handler]
async fn create(
    Admin(admin): Admin,
    State(ctx): State<AppContext>,
    ViewEngine(v): ViewEngine<TeraView>,
    Form(form): Form<CreateUserForm>,
) -> Result<Response> {
    let refuse = |error: &str| -> Result<Response> {
        invalid(form_page(&v, &admin, Some(&form), error, ""))
    };
    let Some(role) = UserRole::parse(&form.role) else {
        return refuse("Choose a valid role.");
    };
    if form.password.chars().count() < MIN_PASSWORD_LENGTH {
        return refuse("The password must be at least 8 characters long.");
    }
    let username = form.username.trim();
    let params = CreateUserParams {
        username: Some(username.to_string()),
        email: form.email.trim().to_string(),
        password: form.password.clone(),
        name: username.to_string(),
        role,
    };
    match users::Model::create_account(&ctx.db, &params).await {
        Ok(user) => {
            tracing::info!(
                admin = %admin.pid,
                user = %user.pid,
                role = form.role,
                "admin created an account"
            );
            form_page(&v, &admin, None, "", "User account created successfully.")
        }
        Err(ModelError::EntityAlreadyExists) => refuse("That username or email is already in use."),
        Err(ModelError::Validation(_)) => {
            refuse("Enter a valid email, and a username of 2 to 64 characters without spaces or @.")
        }
        Err(err) => Err(err.into()),
    }
}

pub fn routes() -> Routes {
    Routes::new()
        .prefix("/ui/admin/users")
        .add("/", get(new))
        .add("/", post(create))
}
