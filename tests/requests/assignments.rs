//! The JSON API for assignments.
use axum::http::{Method, StatusCode};
use grade_o_matic::{app::App, models::assignment_student_extensions};
use loco_rs::testing::prelude::*;
use serde_json::json;
use serial_test::serial;

use super::prepare_data::call;

const ASSIGNMENTS: &str = "/api/assignments";
const OWNERSHIP: &str = "/api/assignments/40000000-0000-0000-0000-000000000001";
const MIDDLEWARE: &str = "/api/assignments/40000000-0000-0000-0000-000000000003";
const INTRO_TO_RUST: &str = "20000000-0000-0000-0000-000000000001";
const WEB_SYSTEMS: &str = "20000000-0000-0000-0000-000000000002";

#[tokio::test]
#[serial]
async fn lists_only_assignments_of_visible_classes() {
    request::<App, _, _>(|request, ctx| async move {
        seed::<App>(&ctx).await.unwrap();
        assert_eq!(
            request.get(ASSIGNMENTS).await.status_code(),
            StatusCode::UNAUTHORIZED
        );
        let other_class = format!("{ASSIGNMENTS}?class_id={WEB_SYSTEMS}");
        for (login, all, in_other_class) in [
            ("admin01", 3, 1),
            ("instructor01", 3, 1),
            ("student01", 3, 1),
            ("student02", 2, 0),
        ] {
            for (path, expected) in [(ASSIGNMENTS, all), (&other_class, in_other_class)] {
                let (status, page) = call(&request, &ctx, login, Method::GET, path, None).await;
                assert_eq!(status, StatusCode::OK);
                assert_eq!(page["total_items"], expected, "{login} {path}");
                assert_eq!(page["items"].as_array().unwrap().len(), expected);
            }
        }
        let (status, _) = call(&request, &ctx, "student02", Method::GET, MIDDLEWARE, None).await;
        assert_eq!(status, StatusCode::NOT_FOUND);
    })
    .await;
}

#[tokio::test]
#[serial]
async fn students_see_their_own_extension() {
    request::<App, _, _>(|request, ctx| async move {
        seed::<App>(&ctx).await.unwrap();
        let later = "2027-03-01T12:00:00Z".parse().unwrap();
        assignment_student_extensions::Model::grant(&ctx.db, 1, 6, later, 4)
            .await
            .unwrap();
        for (login, due) in [("student01", "2027-03-01"), ("student02", "2027-02-01")] {
            let (_, page) = call(&request, &ctx, login, Method::GET, ASSIGNMENTS, None).await;
            let (_, one) = call(&request, &ctx, login, Method::GET, OWNERSHIP, None).await;
            assert_eq!(page["items"][0], one);
            assert!(one["due_at"].as_str().unwrap().starts_with("2027-02-01"));
            let effective = one["effective_due_at"].as_str().unwrap();
            assert!(effective.starts_with(due), "{login} {effective}");
            assert_eq!(one["extension_due_at"].is_null(), login == "student02");
        }
    })
    .await;
}

#[tokio::test]
#[serial]
async fn only_the_class_owner_can_change_assignments() {
    request::<App, _, _>(|request, ctx| async move {
        seed::<App>(&ctx).await.unwrap();
        let body = |title: &str, kind: &str, points: i16| {
            Some(json!({
                "class_id": INTRO_TO_RUST, "title": title, "deadline_type": kind,
                "points": points, "due_at": "2027-04-01T12:00:00Z"
            }))
        };
        let good = || body("Traits", "hard_cutoff", 10);
        for login in ["student01", "ta01"] {
            for (method, path) in [
                (Method::POST, ASSIGNMENTS),
                (Method::PUT, OWNERSHIP),
                (Method::DELETE, OWNERSHIP),
            ] {
                let (status, _) = call(&request, &ctx, login, method, path, good()).await;
                assert_eq!(status, StatusCode::FORBIDDEN, "{login} {path}");
            }
        }

        let me = "instructor01";
        for bad in [
            body(" ", "hard_cutoff", 10),
            body("Traits", "whenever", 10),
            body("Traits", "hard_cutoff", -1),
        ] {
            let (status, _) = call(&request, &ctx, me, Method::POST, ASSIGNMENTS, bad).await;
            assert_eq!(status, StatusCode::BAD_REQUEST);
        }
        let (status, made) = call(&request, &ctx, me, Method::POST, ASSIGNMENTS, good()).await;
        assert_eq!(status, StatusCode::CREATED);
        assert_eq!(made["class_id"], INTRO_TO_RUST);
        assert_eq!(made["deadline_type"], "hard_cutoff");

        let path = format!("{ASSIGNMENTS}/{}", made["id"].as_str().unwrap());
        let change = body("Generics", "soft_deadline", 20);
        let (status, changed) = call(&request, &ctx, me, Method::PUT, &path, change).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(changed["title"], "Generics");
        assert_eq!(changed["points"], 20);
        let (status, _) = call(&request, &ctx, me, Method::DELETE, &path, None).await;
        assert_eq!(status, StatusCode::NO_CONTENT);
        let (status, _) = call(&request, &ctx, me, Method::GET, &path, None).await;
        assert_eq!(status, StatusCode::NOT_FOUND);
    })
    .await;
}
