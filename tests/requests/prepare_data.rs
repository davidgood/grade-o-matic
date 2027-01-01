use axum::http::{HeaderName, HeaderValue, Method, StatusCode};
use grade_o_matic::{
    models::users::{self, RegisterParams},
    views::auth::LoginResponse,
};
use loco_rs::{app::AppContext, testing::prelude::*, TestServer};
use sea_orm::IntoActiveModel;
use serde_json::Value;

const USER_EMAIL: &str = "test@loco.com";
const USER_PASSWORD: &str = "1234";

pub struct LoggedInUser {
    pub user: users::Model,
    pub token: String,
}

/// Adds an unverified student the way the `user:create` task does, minus the
/// email. There is no public registration.
pub async fn add_user(ctx: &AppContext, name: &str, email: &str, password: &str) -> users::Model {
    let params = RegisterParams {
        name: name.to_string(),
        email: email.to_string(),
        password: password.to_string(),
    };
    users::Model::create_with_password(&ctx.db, &params)
        .await
        .unwrap()
        .into_active_model()
        .set_email_verification_sent(&ctx.db)
        .await
        .unwrap()
}

pub async fn init_user_login(request: &TestServer, ctx: &AppContext) -> LoggedInUser {
    add_user(ctx, "loco", USER_EMAIL, USER_PASSWORD).await;

    let response = request
        .post("/api/auth/login")
        .json(&serde_json::json!({
            "email": USER_EMAIL,
            "password": USER_PASSWORD
        }))
        .await;

    let login_response: LoginResponse = serde_json::from_str(&response.text()).unwrap();

    LoggedInUser {
        user: users::Model::find_by_email(&ctx.db, USER_EMAIL)
            .await
            .unwrap(),
        token: login_response.token,
    }
}

pub fn auth_header(token: &str) -> (HeaderName, HeaderValue) {
    let auth_header_value = HeaderValue::from_str(&format!("Bearer {token}")).unwrap();

    (HeaderName::from_static("authorization"), auth_header_value)
}

/// An API login header for a seeded development account.
pub async fn api_login(
    request: &TestServer,
    ctx: &AppContext,
    login: &str,
) -> (users::Model, (HeaderName, HeaderValue)) {
    let response = request
        .post("/api/auth/login")
        .json(&serde_json::json!({ "username": login, "password": "test_password" }))
        .await;
    let response: LoginResponse = response.json();
    let user = users::Model::find_by_login(&ctx.db, login).await.unwrap();
    (user, auth_header(&response.token))
}

/// Sends an API request as a seeded user, returning the status and JSON body.
pub async fn call(
    request: &TestServer,
    ctx: &AppContext,
    login: &str,
    method: Method,
    path: &str,
    body: Option<Value>,
) -> (StatusCode, Value) {
    let (_, (name, value)) = api_login(request, ctx, login).await;
    let mut call = request.method(method, path).add_header(name, value);
    if let Some(body) = body {
        call = call.json(&body);
    }
    let response = call.await;
    let body = serde_json::from_str(&response.text()).unwrap_or(Value::Null);
    (response.status_code(), body)
}

/// Signs the browser in as a seeded account, replacing whoever was before.
pub async fn sign_in_as(request: &mut TestServer, ctx: &AppContext, login: &str) -> users::Model {
    let user = users::Model::find_by_login(&ctx.db, login).await.unwrap();
    request.clear_cookies();
    sign_in(request, ctx, user.pid.to_string()).await.unwrap();
    user
}
