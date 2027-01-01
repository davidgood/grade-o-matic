use axum::http::StatusCode;
use grade_o_matic::{app::App, models::assignment_student_extensions::Model as Extension};
use loco_rs::testing::prelude::*;
use serial_test::serial;

use super::prepare_data::sign_in_as;

const CLASSES: &str = "/ui/students/classes";
const ASSIGNMENTS: &str = "/ui/students/assignments";
const OWNERSHIP: &str = "/ui/students/assignments/40000000-0000-0000-0000-000000000001";
const MIDDLEWARE: &str = "/ui/students/assignments/40000000-0000-0000-0000-000000000003";

#[tokio::test]
#[serial]
async fn student_sees_only_their_classes_and_assignments() {
    request::<App, _, _>(|mut request, ctx| async move {
        seed::<App>(&ctx).await.unwrap();
        // student02 is in "Intro to Rust" only.
        sign_in_as(&mut request, &ctx, "student02").await;
        let html = request.get(CLASSES).await.text();
        assert!(html.contains("Intro to Rust") && !html.contains("Web Systems"));
        let html = request.get(ASSIGNMENTS).await.text();
        assert!(html.contains("2 assignments"));
        assert!(html.contains(OWNERSHIP) && !html.contains(MIDDLEWARE));
        request.get(OWNERSHIP).await.assert_status_ok();
        let response = request.get(MIDDLEWARE).await;
        assert_eq!(response.status_code(), StatusCode::FORBIDDEN);
        assert!(!response.text().contains("HTTP Middleware"));

        for login in ["admin01", "instructor01", "ta01"] {
            sign_in_as(&mut request, &ctx, login).await;
            for url in [CLASSES, ASSIGNMENTS, OWNERSHIP] {
                let status = request.get(url).await.status_code();
                assert_eq!(status, StatusCode::FORBIDDEN, "{login} {url}");
            }
        }
    })
    .await;
}

#[tokio::test]
#[serial]
async fn an_extension_shows_for_its_student_only() {
    request::<App, _, _>(|mut request, ctx| async move {
        seed::<App>(&ctx).await.unwrap();
        let due_at = "2027-02-20T12:00:00Z".parse().unwrap();
        Extension::grant(&ctx.db, 1, 6, due_at, 4).await.unwrap();

        sign_in_as(&mut request, &ctx, "student01").await;
        for url in [ASSIGNMENTS, OWNERSHIP] {
            let html = request.get(url).await.text();
            assert!(html.contains("Feb 20, 2027 12:00 UTC"));
            assert!(html.contains("default Feb 1, 2027 23:59 UTC"));
        }
        sign_in_as(&mut request, &ctx, "student02").await;
        for url in [ASSIGNMENTS, OWNERSHIP] {
            let html = request.get(url).await.text();
            assert!(html.contains("Feb 1, 2027 23:59 UTC"));
            assert!(!html.contains("Extension applied"));
        }
    })
    .await;
}
