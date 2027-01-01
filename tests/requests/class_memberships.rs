//! The JSON API for who is in a class.
use axum::http::{Method, StatusCode};
use grade_o_matic::app::App;
use loco_rs::testing::prelude::*;
use serde_json::{json, Value};
use serial_test::serial;

use super::prepare_data::call;

const MEMBERSHIPS: &str = "/api/class-memberships";
const TA: &str = "/api/class-memberships/30000000-0000-0000-0000-000000000001";
const STUDENT02: &str = "/api/class-memberships/30000000-0000-0000-0000-000000000003";
const WEB_SYSTEMS: &str = "20000000-0000-0000-0000-000000000002";

fn user(id: u8) -> String {
    format!("00000000-0000-0000-0000-{id:012}")
}

fn join(id: u8, role: &str) -> Option<Value> {
    Some(json!({ "class_id": WEB_SYSTEMS, "user_id": user(id), "role": role }))
}

#[tokio::test]
#[serial]
async fn lists_own_memberships_and_those_of_own_classes() {
    request::<App, _, _>(|request, ctx| async move {
        seed::<App>(&ctx).await.unwrap();
        assert_eq!(
            request.get(MEMBERSHIPS).await.status_code(),
            StatusCode::UNAUTHORIZED
        );
        let by_class = format!("{MEMBERSHIPS}?class_id={WEB_SYSTEMS}");
        let by_user = format!("{MEMBERSHIPS}?user_id={}", user(6));
        for (login, all, in_class, of_student01) in [
            ("admin01", 4, 1, 2),
            ("instructor01", 4, 1, 2),
            ("ta01", 1, 0, 0),
            ("student01", 2, 1, 2),
            ("student02", 1, 0, 0),
        ] {
            for (path, expected) in [
                (MEMBERSHIPS, all),
                (&by_class, in_class),
                (&by_user, of_student01),
            ] {
                let (_, page) = call(&request, &ctx, login, Method::GET, path, None).await;
                assert_eq!(page["total_items"], expected, "{login} {path}");
            }
        }
        let (status, _) = call(&request, &ctx, "student01", Method::GET, STUDENT02, None).await;
        assert_eq!(status, StatusCode::NOT_FOUND);
    })
    .await;
}

#[tokio::test]
#[serial]
async fn owner_adds_changes_and_removes_members() {
    request::<App, _, _>(|request, ctx| async move {
        seed::<App>(&ctx).await.unwrap();
        let me = "instructor01";
        for (body, expected) in [
            // Already in the class.
            (join(6, "student"), StatusCode::CONFLICT),
            // Not a class role, a role the account cannot have, and accounts
            // that are not students or TAs, or do not exist.
            (join(7, "owner"), StatusCode::BAD_REQUEST),
            (join(5, "student"), StatusCode::BAD_REQUEST),
            (join(3, "ta"), StatusCode::BAD_REQUEST),
            (join(99, "student"), StatusCode::BAD_REQUEST),
        ] {
            let (status, _) = call(&request, &ctx, me, Method::POST, MEMBERSHIPS, body).await;
            assert_eq!(status, expected);
        }
        let body = join(7, "student");
        let (status, made) = call(&request, &ctx, me, Method::POST, MEMBERSHIPS, body).await;
        assert_eq!(status, StatusCode::CREATED);
        assert_eq!(made["user_id"], user(7));
        assert_eq!(made["class_id"], WEB_SYSTEMS);

        let path = format!("{MEMBERSHIPS}/{}", made["id"].as_str().unwrap());
        let body = Some(json!({ "role": "ta" }));
        let (status, changed) = call(&request, &ctx, me, Method::PUT, &path, body).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(changed["role"], "ta");
        let (status, _) = call(&request, &ctx, me, Method::DELETE, &path, None).await;
        assert_eq!(status, StatusCode::NO_CONTENT);
        let (status, _) = call(&request, &ctx, me, Method::GET, &path, None).await;
        assert_eq!(status, StatusCode::NOT_FOUND);
    })
    .await;
}

#[tokio::test]
#[serial]
async fn members_cannot_change_the_roster() {
    request::<App, _, _>(|request, ctx| async move {
        seed::<App>(&ctx).await.unwrap();
        for (login, own) in [("ta01", TA), ("student02", STUDENT02)] {
            let role = Some(json!({ "role": "ta" }));
            let mut join_rust = join(7, "student").unwrap();
            join_rust["class_id"] = json!("20000000-0000-0000-0000-000000000001");
            for (method, path, body) in [
                (Method::POST, MEMBERSHIPS, Some(join_rust)),
                (Method::PUT, own, role),
                (Method::DELETE, own, None),
            ] {
                let (status, _) = call(&request, &ctx, login, method, path, body).await;
                assert_eq!(status, StatusCode::FORBIDDEN, "{login} {path}");
            }
        }
    })
    .await;
}
