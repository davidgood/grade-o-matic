use axum::http::StatusCode;
use grade_o_matic::{app::App, models::users};
use loco_rs::testing::prelude::*;
use sea_orm::IntoActiveModel;
use serial_test::serial;

const ADMIN_PAGE: &str = "/ui/admin/users";

// Macros rather than functions: Loco does not re-export the response type, and
// naming it is not worth a dependency.
macro_rules! submit_login {
    ($request:expr_2021, $login:expr_2021, $password:expr_2021) => {
        $request
            .post("/ui/login")
            .form(&[("username", $login), ("password", $password)])
            .await
    };
}

macro_rules! location {
    ($response:expr_2021) => {
        $response.header("location").to_str().unwrap().to_string()
    };
}

#[tokio::test]
#[serial]
async fn can_sign_in_and_out_with_username_or_email() {
    request::<App, _, _>(|mut request, ctx| async move {
        seed::<App>(&ctx).await.unwrap();
        assert!(request.get("/ui/login").await.text().contains("Sign In"));

        for login in ["admin01", "admin01@example.com"] {
            let response = submit_login!(request, login, "test_password");
            assert_eq!(response.status_code(), StatusCode::SEE_OTHER);
            assert_eq!(location!(response), "/");
            let cookies = response.cookies();
            assert!(
                cookies
                    .iter()
                    .all(|cookie| cookie.http_only() == Some(true))
            );
            request.add_cookies(cookies.clone());
            request.get(ADMIN_PAGE).await.assert_status_ok();
            assert_eq!(location!(request.get("/ui/login").await), "/");

            let response = request.post("/ui/logout").await;
            assert_eq!(location!(response), "/ui/login");

            // The session itself is gone: keeping the old cookie does not help.
            request.clear_cookies();
            request.add_cookies(cookies);
            let response = request
                .get(ADMIN_PAGE)
                .add_header("accept", "text/html")
                .await;
            assert!(location!(response).starts_with("/ui/login"));
            request.clear_cookies();
        }
    })
    .await;
}

#[tokio::test]
#[serial]
async fn failed_sign_in_does_not_reveal_who_exists() {
    request::<App, _, _>(|request, ctx| async move {
        seed::<App>(&ctx).await.unwrap();
        for login in ["admin01", "nobody"] {
            let response = submit_login!(request, login, "wrong");
            assert_eq!(response.status_code(), StatusCode::UNAUTHORIZED);
            assert!(response.text().contains("Wrong username or password."));
            assert!(response.cookies().iter().next().is_none());
        }
        let hostile = submit_login!(request, "\"><script>alert(1)</script>", "x");
        assert!(!hostile.text().contains("<script>alert"));
    })
    .await;
}

#[tokio::test]
#[serial]
async fn cross_site_sign_in_is_refused() {
    request::<App, _, _>(|request, ctx| async move {
        seed::<App>(&ctx).await.unwrap();
        let response = request
            .post("/ui/login")
            .add_header("sec-fetch-site", "cross-site")
            .form(&[("username", "admin01"), ("password", "test_password")])
            .await;
        assert_eq!(response.status_code(), StatusCode::FORBIDDEN);
    })
    .await;
}

#[tokio::test]
#[serial]
async fn resetting_the_password_ends_existing_sessions() {
    request::<App, _, _>(|mut request, ctx| async move {
        seed::<App>(&ctx).await.unwrap();
        let admin = users::Model::find_by_login(&ctx.db, "admin01")
            .await
            .unwrap();
        sign_in(&mut request, &ctx, admin.pid.to_string())
            .await
            .unwrap();
        request.get(ADMIN_PAGE).await.assert_status_ok();

        let admin = admin
            .into_active_model()
            .set_forgot_password_sent(&ctx.db)
            .await
            .unwrap();
        request
            .post("/api/auth/reset")
            .json(&serde_json::json!({
                "token": admin.reset_token,
                "password": "a-new-password",
            }))
            .await
            .assert_status_ok();
        let response = request.get(ADMIN_PAGE).await;
        assert_ne!(response.status_code(), StatusCode::OK);
    })
    .await;
}
