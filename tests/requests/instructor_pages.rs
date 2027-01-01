use axum::http::StatusCode;
use grade_o_matic::{
    app::App,
    models::{
        AssignmentDeadlineType, ClassMembershipRole,
        assignment_student_extensions::Model as Extension,
        assignments,
        class_memberships::Model as Membership,
        classes::{self, ClassParams},
        users,
    },
};
use loco_rs::testing::prelude::*;
use sea_orm::EntityTrait;
use serial_test::serial;

use super::prepare_data::sign_in_as;

const CLASSES: &str = "/ui/instructors/classes";
const INTRO: &str = "/ui/instructors/classes/20000000-0000-0000-0000-000000000001";
const OWNERSHIP: &str = "/ui/instructors/assignments/40000000-0000-0000-0000-000000000001";
const MISSING: &str = "99999999-9999-9999-9999-999999999999";
const STUDENT01: &str = "00000000-0000-0000-0000-000000000006";

const fn assignment_form<'a>(
    title: &'a str,
    points: &'a str,
    due_at: &'a str,
    deadline_type: &'a str,
) -> [(&'static str, &'a str); 5] {
    [
        ("title", title),
        ("description", "  "),
        ("points", points),
        ("due_at", due_at),
        ("deadline_type", deadline_type),
    ]
}

#[tokio::test]
#[serial]
async fn only_the_owner_or_an_admin_can_manage_a_class() {
    request::<App, _, _>(|mut request, ctx| async move {
        seed::<App>(&ctx).await.unwrap();
        users::Model::create_account(
            &ctx.db,
            &users::CreateUserParams {
                username: Some("rival".to_string()),
                email: "rival@example.com".to_string(),
                password: "long-enough".to_string(),
                name: "rival".to_string(),
                role: grade_o_matic::models::UserRole::Instructor,
            },
        )
        .await
        .unwrap();
        let membership = Membership::find_for(&ctx.db, 1, 6).await.unwrap().unwrap();
        let pages = [
            INTRO.to_string(),
            format!("{INTRO}/edit"),
            format!("{INTRO}/assignments/new"),
            format!("{OWNERSHIP}/edit"),
        ];
        // Valid submissions, so only the permission check can refuse them.
        let assignment = assignment_form("Hacked", "1", "", "hard_cutoff").to_vec();
        let submissions = [
            (format!("{INTRO}/edit"), vec![("title", "Hacked")]),
            (
                format!("{INTRO}/roster"),
                vec![("student", "11111111-1111-1111-1111-111111111111")],
            ),
            (format!("{INTRO}/roster/{}/delete", membership.pid), vec![]),
            (format!("{INTRO}/assignments/new"), assignment.clone()),
            (format!("{OWNERSHIP}/edit"), assignment),
            (
                format!("{OWNERSHIP}/students/{STUDENT01}/extension"),
                vec![("due_at", "2027-03-01T10:00")],
            ),
            (
                format!("{OWNERSHIP}/students/{STUDENT01}/extension/delete"),
                vec![],
            ),
        ];

        for login in ["rival", "ta01", "student01"] {
            sign_in_as(&mut request, &ctx, login).await;
            for url in &pages {
                let status = request.get(url).await.status_code();
                assert_eq!(status, StatusCode::FORBIDDEN, "{login} GET {url}");
            }
            for (url, form) in &submissions {
                let status = request.post(url).form(form).await.status_code();
                assert_eq!(status, StatusCode::FORBIDDEN, "{login} POST {url}");
            }
        }
        request.clear_cookies();
        for (url, form) in &submissions {
            let status = request.post(url).form(form).await.status_code();
            assert_eq!(status, StatusCode::UNAUTHORIZED, "signed out POST {url}");
        }
        let class = classes::Entity::find_by_id(1).one(&ctx.db).await.unwrap();
        assert_eq!(class.unwrap().title, "Intro to Rust");
        assert_eq!(Membership::roster(&ctx.db, 1).await.unwrap().len(), 3);
        let list = assignments::Model::list_for_class(&ctx.db, 1).await;
        assert_eq!(list.unwrap().len(), 2);
        let extensions = Extension::list_for_assignment(&ctx.db, 1).await.unwrap();
        assert!(extensions.is_empty());

        for login in ["admin01", "instructor01"] {
            sign_in_as(&mut request, &ctx, login).await;
            for url in &pages {
                request.get(url).await.assert_status_ok();
            }
            let missing = request.get(&format!("{CLASSES}/{MISSING}")).await;
            assert_eq!(missing.status_code(), StatusCode::NOT_FOUND);
        }
    })
    .await;
}

#[tokio::test]
#[serial]
async fn lists_show_what_each_person_works_with() {
    request::<App, _, _>(|mut request, ctx| async move {
        seed::<App>(&ctx).await.unwrap();
        sign_in_as(&mut request, &ctx, "student01").await;
        for url in [CLASSES, "/ui/instructors/assignments", "/ui/admin/users"] {
            let status = request.get(url).await.status_code();
            assert_eq!(status, StatusCode::FORBIDDEN);
        }

        sign_in_as(&mut request, &ctx, "ta01").await;
        let html = request.get(CLASSES).await.text();
        assert!(html.contains("Intro to Rust") && !html.contains("Web Systems"));
        assert!(!html.contains(INTRO), "a TA cannot open the class");
        assert!(!html.contains("Create New Class"));
        let html = request.get("/ui/instructors/assignments").await.text();
        assert!(html.contains("2 assignments") && !html.contains(OWNERSHIP));

        for login in ["instructor01", "admin01"] {
            sign_in_as(&mut request, &ctx, login).await;
            let html = request.get(CLASSES).await.text();
            assert!(html.contains(INTRO) && html.contains("Web Systems"));
            assert!(html.contains("Create New Class"));
            let html = request.get("/ui/instructors/assignments").await.text();
            assert!(html.contains("3 assignments") && html.contains(OWNERSHIP));
            assert!(html.contains("Feb 1, 2027 23:59 UTC"));
        }
        let table = request
            .get("/ui/instructors/fragments/assignments/table")
            .await
            .text();
        assert!(table.contains("3 assignments") && !table.contains("<html"));
    })
    .await;
}

#[tokio::test]
#[serial]
async fn instructor_creates_and_edits_a_class() {
    request::<App, _, _>(|mut request, ctx| async move {
        seed::<App>(&ctx).await.unwrap();
        let instructor = sign_in_as(&mut request, &ctx, "instructor01").await;
        let new = format!("{CLASSES}/new");
        request.get(&new).await.assert_status_ok();

        let long = "x".repeat(256);
        for title in ["   ", long.as_str()] {
            let form = [("title", title), ("term", "Fall <b>"), ("description", "")];
            let response = request.post(&new).form(&form).await;
            assert_eq!(response.status_code(), StatusCode::BAD_REQUEST);
            let html = response.text();
            assert!(html.contains("Enter a title"));
            assert!(html.contains("Fall &lt;b&gt;"), "keeps and escapes input");
        }

        let form = [
            ("title", " Compilers "),
            ("term", " "),
            ("description", "Fun"),
        ];
        let response = request.post(&new).form(&form).await;
        assert_eq!(response.status_code(), StatusCode::SEE_OTHER);
        let url = response.header("location").to_str().unwrap().to_string();
        let html = request.get(&url).await.text();
        assert!(html.contains("No students are currently enrolled."));
        assert!(html.contains("No assignments in this class yet."));

        let classes = classes::Model::list_visible(&ctx.db, &instructor).await;
        let class = classes.unwrap().remove(0);
        assert_eq!(class.title, "Compilers");
        assert_eq!(class.term, None);
        assert_eq!(class.owner_id, instructor.id);

        // An admin's edit leaves the class with its owner.
        let admin = sign_in_as(&mut request, &ctx, "admin01").await;
        let form = [("title", "Compilers II"), ("term", ""), ("description", "")];
        let response = request.post(&format!("{url}/edit")).form(&form).await;
        assert_eq!(response.header("location").to_str().unwrap(), url);
        let class = classes::Model::find_by_pid(&ctx.db, class.pid).await;
        let class = class.unwrap();
        assert_eq!(class.title, "Compilers II");
        assert_eq!(class.description, None);
        assert_eq!(class.owner_id, instructor.id);
        assert_eq!(class.modified_by, Some(admin.id));
    })
    .await;
}

#[tokio::test]
#[serial]
async fn instructor_manages_the_roster() {
    request::<App, _, _>(|mut request, ctx| async move {
        seed::<App>(&ctx).await.unwrap();
        sign_in_as(&mut request, &ctx, "instructor01").await;
        let class = classes::Model::create(
            &ctx.db,
            &ClassParams {
                title: "Compilers".to_string(),
                description: None,
                term: None,
            },
            4,
            4,
        )
        .await
        .unwrap();
        let url = format!("{CLASSES}/{}", class.pid);
        let html = request.get(&url).await.text();
        assert!(html.contains(STUDENT01), "student01 can be chosen");
        assert!(!html.contains("instructor01@example.com"));

        // Twice: a double click must not fail.
        for _ in 0..2 {
            let response = request
                .post(&format!("{url}/roster"))
                .form(&[("student", STUDENT01)])
                .await;
            assert_eq!(response.header("location").to_str().unwrap(), url);
        }
        let roster = Membership::roster(&ctx.db, class.id).await.unwrap();
        assert_eq!(roster.len(), 1);
        assert_eq!(roster[0].0.role, ClassMembershipRole::Student);
        let html = request.get(&url).await.text();
        assert!(!html.contains(&format!(r#"<option value="{STUDENT01}""#)));

        let ta = "00000000-0000-0000-0000-000000000005";
        for student in ["", "nonsense", MISSING, ta] {
            let response = request
                .post(&format!("{url}/roster"))
                .form(&[("student", student)])
                .await;
            assert_eq!(response.status_code(), StatusCode::BAD_REQUEST);
            assert!(response.text().contains("Choose a student"));
        }

        // A membership is removed through its own class only.
        let other = Membership::find_for(&ctx.db, 1, 6).await.unwrap().unwrap();
        let remove = |pid| format!("{url}/roster/{pid}/delete");
        let response = request.post(&remove(other.pid)).await;
        assert_eq!(response.status_code(), StatusCode::FORBIDDEN);
        let response = request.post(&remove(roster[0].0.pid)).await;
        assert_eq!(response.status_code(), StatusCode::SEE_OTHER);
        let roster = Membership::roster(&ctx.db, class.id).await.unwrap();
        assert!(roster.is_empty());
        assert!(Membership::find_for(&ctx.db, 1, 6).await.unwrap().is_some());
    })
    .await;
}

#[tokio::test]
#[serial]
async fn instructor_creates_and_edits_an_assignment() {
    request::<App, _, _>(|mut request, ctx| async move {
        seed::<App>(&ctx).await.unwrap();
        sign_in_as(&mut request, &ctx, "instructor01").await;
        let new = format!("{INTRO}/assignments/new");
        let edit = format!("{OWNERSHIP}/edit");
        let due = "2027-03-01T10:30";
        for (form, message) in [
            (assignment_form(" ", "5", due, "hard_cutoff"), "title"),
            (assignment_form("T", "-1", due, "hard_cutoff"), "Points"),
            (assignment_form("T", "40000", due, "hard_cutoff"), "Points"),
            (assignment_form("T", "ten", due, "hard_cutoff"), "Points"),
            (assignment_form("T", "5", "soon", "hard_cutoff"), "due date"),
            (assignment_form("T", "5", due, "whenever"), "deadline type"),
        ] {
            for url in [&new, &edit] {
                let response = request.post(url).form(&form).await;
                assert_eq!(response.status_code(), StatusCode::BAD_REQUEST);
                let html = response.text();
                let error = html.split(r#"role="alert">"#).nth(1).unwrap();
                let error = error.split("</div>").next().unwrap();
                assert!(error.contains(message), "{error}");
                // What was typed is kept, whichever field was wrong.
                assert!(html.contains(&format!(r#"value="{}""#, form[2].1)));
            }
        }

        let form = assignment_form("Traits", "10", due, "hard_cutoff");
        let response = request.post(&new).form(&form).await;
        assert_eq!(response.status_code(), StatusCode::SEE_OTHER);
        let url = response.header("location").to_str().unwrap().to_string();
        let html = request.get(&url).await.text();
        assert!(html.contains(r#"value="2027-03-01T10:30""#));
        let pid = url.split('/').nth(4).unwrap().parse().unwrap();
        let assignment = assignments::Model::find_by_pid(&ctx.db, pid).await;
        let assignment = assignment.unwrap();
        assert_eq!(assignment.description, None);
        assert_eq!(
            assignment.due_at.unwrap().to_rfc3339(),
            "2027-03-01T10:30:00+00:00"
        );

        let form = assignment_form("Traits II", "0", "", "soft_deadline");
        let response = request.post(&url).form(&form).await;
        assert_eq!(response.header("location").to_str().unwrap(), INTRO);
        let assignment = assignments::Model::find_by_pid(&ctx.db, pid).await;
        let assignment = assignment.unwrap();
        assert_eq!(assignment.title, "Traits II");
        assert_eq!(assignment.points, Some(0));
        assert_eq!(assignment.due_at, None);
        assert_eq!(
            assignment.deadline_type,
            AssignmentDeadlineType::SoftDeadline
        );
    })
    .await;
}

#[tokio::test]
#[serial]
async fn instructor_grants_and_removes_an_extension() {
    request::<App, _, _>(|mut request, ctx| async move {
        seed::<App>(&ctx).await.unwrap();
        sign_in_as(&mut request, &ctx, "instructor01").await;
        let edit = format!("{OWNERSHIP}/edit");
        let url = |student: &str| format!("{OWNERSHIP}/students/{student}/extension");
        let html = request.get(&edit).await.text();
        assert!(html.contains("Extension for student01"));
        assert!(!html.contains("Extension for ta01"));
        assert!(!html.contains("Remove extension"));

        let good = [("due_at", "2027-02-10T08:00")];
        let response = request.post(&url(STUDENT01)).form(&good).await;
        assert_eq!(response.header("location").to_str().unwrap(), edit);
        let html = request.get(&edit).await.text();
        assert!(html.contains("Feb 10, 2027 08:00 UTC"));
        assert!(html.contains("Remove extension for student01"));

        let bad = [("due_at", "")];
        let response = request.post(&url(STUDENT01)).form(&bad).await;
        assert_eq!(response.status_code(), StatusCode::BAD_REQUEST);
        assert!(response.text().contains("valid extension date"));

        // The TA and someone outside the class are not students of it.
        let ta = "00000000-0000-0000-0000-000000000005";
        for person in [ta, "11111111-1111-1111-1111-111111111111", MISSING] {
            let response = request.post(&url(person)).form(&good).await;
            assert_eq!(response.status_code(), StatusCode::NOT_FOUND);
        }

        let remove = format!("{}/delete", url(STUDENT01));
        let response = request.post(&remove).await;
        assert_eq!(response.status_code(), StatusCode::SEE_OTHER);
        let left = Extension::list_for_assignment(&ctx.db, 1).await.unwrap();
        assert!(left.is_empty());
    })
    .await;
}
