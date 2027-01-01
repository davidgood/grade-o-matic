use axum::http::StatusCode;
use grade_o_matic::{
    app::App,
    models::{UserRole, users},
};
use loco_rs::testing::prelude::*;
use serial_test::serial;

use super::prepare_data::sign_in_as;

const PAGE: &str = "/ui/admin/users";

const fn form<'a>(
    username: &'a str,
    email: &'a str,
    role: &'a str,
    password: &'a str,
) -> [(&'static str, &'a str); 4] {
    [
        ("username", username),
        ("email", email),
        ("role", role),
        ("password", password),
    ]
}

#[tokio::test]
#[serial]
async fn only_admins_can_reach_account_creation() {
    request::<App, _, _>(|mut request, ctx| async move {
        seed::<App>(&ctx).await.unwrap();
        let attempt = form("sneaky", "sneaky@example.com", "admin", "long-enough");

        let response = request.get(PAGE).add_header("accept", "text/html").await;
        assert_eq!(response.status_code(), StatusCode::SEE_OTHER);
        let response = request.post(PAGE).form(&attempt).await;
        assert_ne!(response.status_code(), StatusCode::OK);

        for login in ["instructor01", "ta01", "student01"] {
            sign_in_as(&mut request, &ctx, login).await;
            let response = request.get(PAGE).await;
            assert_eq!(response.status_code(), StatusCode::FORBIDDEN);
            let response = request.post(PAGE).form(&attempt).await;
            assert_eq!(response.status_code(), StatusCode::FORBIDDEN);
        }
        assert!(
            users::Model::find_by_login(&ctx.db, "sneaky")
                .await
                .is_err()
        );
    })
    .await;
}

#[tokio::test]
#[serial]
async fn admin_creates_an_account_that_can_sign_in() {
    request::<App, _, _>(|mut request, ctx| async move {
        seed::<App>(&ctx).await.unwrap();
        sign_in_as(&mut request, &ctx, "admin01").await;
        let response = request
            .post(PAGE)
            .form(&form(
                "prof",
                "prof@example.com",
                "instructor",
                "long-enough",
            ))
            .await;
        response.assert_status_ok();
        assert!(response.text().contains("created successfully"));

        let user = users::Model::find_by_login(&ctx.db, "prof").await.unwrap();
        assert_eq!(user.role, UserRole::Instructor);
        assert!(user.verify_password("long-enough"));
    })
    .await;
}

#[tokio::test]
#[serial]
async fn refuses_invalid_accounts_and_keeps_what_was_typed() {
    request::<App, _, _>(|mut request, ctx| async move {
        seed::<App>(&ctx).await.unwrap();
        sign_in_as(&mut request, &ctx, "admin01").await;
        for (form, message) in [
            (
                form("new", "new@example.com", "root", "long-enough"),
                "valid role",
            ),
            (form("new", "new@example.com", "ta", "short"), "at least 8"),
            (
                form("new", "not-an-email", "ta", "long-enough"),
                "valid email",
            ),
            (
                form("a b", "new@example.com", "ta", "long-enough"),
                "without spaces",
            ),
            (
                form("ta01", "new@example.com", "ta", "long-enough"),
                "already in use",
            ),
        ] {
            let response = request.post(PAGE).form(&form).await;
            assert_eq!(response.status_code(), StatusCode::BAD_REQUEST);
            let html = response.text();
            assert!(html.contains(message), "expected {message:?} in {html}");
            assert!(html.contains(form[1].1));
            assert!(!html.contains("long-enough"));
        }
        assert!(
            users::Model::find_by_email(&ctx.db, "new@example.com")
                .await
                .is_err()
        );
    })
    .await;
}
