use axum::http::StatusCode;
use grade_o_matic::app::App;
use loco_rs::testing::prelude::*;
use serial_test::serial;

use super::prepare_data::sign_in_as;

#[tokio::test]
#[serial]
async fn dashboard_requires_sign_in() {
    request::<App, _, _>(|request, _ctx| async move {
        let response = request.get("/").add_header("accept", "text/html").await;
        assert_eq!(response.status_code(), StatusCode::SEE_OTHER);
        let location = response.header("location");
        assert!(location.to_str().unwrap().starts_with("/ui/login"));

        // The login page has no menu, and its stylesheet is served.
        let login = request.get("/ui/login").await.text();
        assert!(!login.contains("Logout"));
        assert!(login.contains("/static/grade-o-matic.min.css"));
        let css = request.get("/static/grade-o-matic.min.css").await;
        css.assert_status_ok();
    })
    .await;
}

/// Each dashboard offers only links its reader may open.
#[tokio::test]
#[serial]
async fn each_role_gets_a_dashboard_whose_links_work() {
    request::<App, _, _>(|mut request, ctx| async move {
        seed::<App>(&ctx).await.unwrap();
        for (login, heading) in [
            ("admin01", "Admin Control Center"),
            ("instructor01", "Instructor Workspace"),
            ("ta01", "Teaching Assistant Workspace"),
            ("student01", "Student Dashboard"),
        ] {
            sign_in_as(&mut request, &ctx, login).await;
            let html = request.get("/").await.text();
            assert!(html.contains(heading), "{login}: {html}");
            assert!(html.contains(r#"action="/ui/logout""#));
            assert_eq!(html.contains("/ui/admin/users"), login == "admin01");

            let links: Vec<_> = html
                .split("href=\"")
                .skip(1)
                .filter_map(|rest| rest.split('"').next())
                .filter(|link| link.starts_with('/'))
                .collect();
            assert!(links.len() > 4);
            for link in links {
                let status = request.get(link).await.status_code();
                assert_eq!(status, StatusCode::OK, "{login} cannot open {link}");
            }
        }
    })
    .await;
}
