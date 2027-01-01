//! The JSON API for accounts.
use axum::http::{Method, StatusCode};
use grade_o_matic::app::App;
use loco_rs::testing::prelude::*;
use serde_json::{Value, json};
use serial_test::serial;

use super::prepare_data::{api_login, call};

const USERS: &str = "/api/users";
const ADMIN: &str = "/api/users/00000000-0000-0000-0000-000000000003";
const INSTRUCTOR: &str = "/api/users/00000000-0000-0000-0000-000000000004";
const STUDENT: &str = "/api/users/00000000-0000-0000-0000-000000000006";

fn account(username: &str, email: &str, password: &str, role: &str) -> Option<Value> {
    Some(json!({ "username": username, "email": email, "password": password, "role": role }))
}

#[tokio::test]
#[serial]
async fn teachers_look_up_accounts_and_students_cannot() {
    request::<App, _, _>(|request, ctx| async move {
        seed::<App>(&ctx).await.unwrap();
        assert_eq!(
            request.get(USERS).await.status_code(),
            StatusCode::UNAUTHORIZED
        );
        let by_name = format!("{USERS}?username=student01");
        let by_email = format!("{USERS}?email=admin01@example.com");
        for (login, all, admins) in [("admin01", 8, 1), ("instructor01", 6, 0)] {
            for (path, expected) in [(USERS, all), (&by_name, 1), (&by_email, admins)] {
                let (_, page) = call(&request, &ctx, login, Method::GET, path, None).await;
                assert_eq!(page["total_items"], expected, "{login} {path}");
                let text = page.to_string();
                assert!(!text.contains("password") && !text.contains("api_key"));
            }
        }
        let (status, _) = call(&request, &ctx, "instructor01", Method::GET, ADMIN, None).await;
        assert_eq!(status, StatusCode::NOT_FOUND);
        for login in ["ta01", "student01", "apitest01"] {
            for path in [USERS, STUDENT] {
                let (status, _) = call(&request, &ctx, login, Method::GET, path, None).await;
                assert_eq!(status, StatusCode::FORBIDDEN, "{login} {path}");
            }
        }
    })
    .await;
}

#[tokio::test]
#[serial]
async fn admin_creates_renames_and_deletes_accounts() {
    request::<App, _, _>(|request, ctx| async move {
        seed::<App>(&ctx).await.unwrap();
        let me = "admin01";
        for (body, expected) in [
            (
                account("new", "new@example.com", "short", "ta"),
                StatusCode::BAD_REQUEST,
            ),
            (
                account("new", "not-an-email", "test_password", "ta"),
                StatusCode::BAD_REQUEST,
            ),
            (
                account("new", "new@example.com", "test_password", "owner"),
                StatusCode::BAD_REQUEST,
            ),
            (
                account("student01", "new@example.com", "test_password", "ta"),
                StatusCode::CONFLICT,
            ),
        ] {
            let (status, _) = call(&request, &ctx, me, Method::POST, USERS, body).await;
            assert_eq!(status, expected);
        }
        let body = account("new", "new@example.com", "test_password", "ta");
        let (status, made) = call(&request, &ctx, me, Method::POST, USERS, body).await;
        assert_eq!(status, StatusCode::CREATED);
        assert_eq!(made["role"], "ta");
        let path = format!("{USERS}/{}", made["id"].as_str().unwrap());

        for (username, expected) in [
            ("student01", StatusCode::CONFLICT),
            ("", StatusCode::BAD_REQUEST),
            ("newer", StatusCode::OK),
        ] {
            let body = Some(json!({ "username": username, "email": "new@example.com" }));
            let (status, _) = call(&request, &ctx, me, Method::PUT, &path, body).await;
            assert_eq!(status, expected, "{username:?}");
        }
        // The new name signs in, and stops working with the account.
        let (_, (name, value)) = api_login(&request, &ctx, "newer").await;
        let (status, _) = call(&request, &ctx, me, Method::DELETE, &path, None).await;
        assert_eq!(status, StatusCode::NO_CONTENT);
        let response = request.get("/api/classes").add_header(name, value).await;
        assert_eq!(response.status_code(), StatusCode::UNAUTHORIZED);

        // Themselves, and someone whose classes would be left without an owner.
        for (path, expected) in [
            (ADMIN, StatusCode::BAD_REQUEST),
            (INSTRUCTOR, StatusCode::CONFLICT),
            (STUDENT, StatusCode::NO_CONTENT),
        ] {
            let (status, _) = call(&request, &ctx, me, Method::DELETE, path, None).await;
            assert_eq!(status, expected, "{path}");
        }
    })
    .await;
}

#[tokio::test]
#[serial]
async fn only_admins_change_accounts() {
    request::<App, _, _>(|request, ctx| async move {
        seed::<App>(&ctx).await.unwrap();
        for login in ["instructor01", "student01"] {
            for (method, path, body) in [
                (
                    Method::POST,
                    USERS,
                    account("me2", "me2@example.com", "test_password", "admin"),
                ),
                (
                    Method::PUT,
                    STUDENT,
                    Some(json!({ "username": "x", "email": "x@example.com" })),
                ),
                (Method::DELETE, STUDENT, None),
            ] {
                let (status, _) = call(&request, &ctx, login, method, path, body).await;
                assert_eq!(status, StatusCode::FORBIDDEN, "{login} {path}");
            }
        }
    })
    .await;
}
