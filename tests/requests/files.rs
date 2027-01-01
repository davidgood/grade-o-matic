//! Handing out files, handing in work, and who may download either.
use std::path::Path;

use axum::{
    body::Bytes,
    http::{Method, StatusCode},
};
use chrono::{Duration, Utc};
use grade_o_matic::{
    app::App,
    models::{
        AssignmentDeadlineType, ClassMembershipRole,
        assignment_attachments::Model as Attachment,
        assignment_student_extensions,
        assignments::{self, AssignmentParams},
        class_memberships::Model as Membership,
        uploaded_files, users,
    },
};
use loco_rs::{app::AppContext, testing::prelude::*};
use sea_orm::{EntityTrait, IntoActiveModel, ModelTrait};
use serial_test::serial;

use super::prepare_data::{api_login, call, sign_in_as};

const TEACH: &str = "/ui/instructors/assignments/40000000-0000-0000-0000-000000000001";
const WORK: &str = "/ui/students/assignments/40000000-0000-0000-0000-000000000001";
const STUDENT01: &str = "00000000-0000-0000-0000-000000000006";
const ASSIGNMENT: i64 = 1;
const INSTRUCTOR: i64 = 4;
const STUDENT: i64 = 6;
const OTHER_STUDENT: i64 = 7;
const MULTIPART: &str = "multipart/form-data; boundary=BOUNDARY";

/// A browser's upload form: each part is a field, a file name if it is a file,
/// and its content.
fn form(parts: &[(&str, Option<&str>, &str)]) -> Bytes {
    let mut body = String::new();
    for (field, file_name, content) in parts {
        body += &format!("--BOUNDARY\r\nContent-Disposition: form-data; name=\"{field}\"");
        if let Some(name) = file_name {
            body += &format!("; filename=\"{name}\"\r\nContent-Type: text/html");
        }
        body += &format!("\r\n\r\n{content}\r\n");
    }
    (body + "--BOUNDARY--\r\n").into()
}

macro_rules! upload {
    ($request:expr_2021, $url:expr_2021, $parts:expr_2021) => {
        $request
            .post($url)
            .content_type(MULTIPART)
            .bytes(form($parts))
            .await
    };
}

/// Sets the due date relative to now: negative minutes are in the past.
async fn set_deadline(ctx: &AppContext, kind: AssignmentDeadlineType, minutes: i64) {
    let assignment = assignments::Entity::find_by_id(ASSIGNMENT)
        .one(&ctx.db)
        .await
        .unwrap()
        .unwrap();
    let params = AssignmentParams {
        title: assignment.title.clone(),
        description: None,
        due_at: Some((Utc::now() + Duration::minutes(minutes)).into()),
        deadline_type: kind,
        points: None,
    };
    let item = assignment.into_active_model();
    item.update_details(&ctx.db, &params, INSTRUCTOR)
        .await
        .unwrap();
}

async fn submitted(ctx: &AppContext, student: i64) -> Vec<uploaded_files::Model> {
    let rows = Attachment::list_submitted(&ctx.db, ASSIGNMENT, student).await;
    rows.unwrap().into_iter().map(|(_, file)| file).collect()
}

#[tokio::test]
#[serial]
async fn student_submits_files_and_pasted_code() {
    request::<App, _, _>(|mut request, ctx| async move {
        seed::<App>(&ctx).await.unwrap();
        set_deadline(&ctx, AssignmentDeadlineType::HardCutoff, 60).await;
        sign_in_as(&mut request, &ctx, "student01").await;
        let response = upload!(
            request,
            &format!("{WORK}/submit"),
            &[
                ("code_submission", None, "print('<script>')"),
                ("attachments", Some("main.py"), "x = 1"),
                ("attachments", Some("Notes é.txt"), "hello"),
            ]
        );
        assert_eq!(response.status_code(), StatusCode::SEE_OTHER);
        let location = response.header("location").to_str().unwrap().to_string();
        let html = request.get(&location).await.text();
        assert!(html.contains("Submission received."));
        assert!(html.contains("main.py") && !html.contains("Late submission"));

        let files = submitted(&ctx, STUDENT).await;
        assert_eq!(files.len(), 3);
        for (name, content) in [
            ("main.py", "x = 1"),
            ("Notes é.txt", "hello"),
            ("code-submission-", "print('<script>')"),
        ] {
            let file = files.iter().find(|f| f.original_name.starts_with(name));
            let file = file.unwrap();
            assert!(!file.storage_path.contains("main"));
            assert_eq!(file.file_size, i64::try_from(content.len()).unwrap());
            let response = request.get(&format!("/ui/files/{}", file.pid)).await;
            response.assert_status_ok();
            assert_eq!(response.text(), content);
            // Nothing a student uploads may open as a page on this site.
            let disposition = response.header("content-disposition");
            assert!(disposition.to_str().unwrap().starts_with("attachment;"));
            assert_eq!(response.header("x-content-type-options"), "nosniff");
        }
        assert!(submitted(&ctx, OTHER_STUDENT).await.is_empty());
    })
    .await;
}

#[tokio::test]
#[serial]
async fn refuses_bad_uploads_and_keeps_pasted_code() {
    request::<App, _, _>(|mut request, ctx| async move {
        seed::<App>(&ctx).await.unwrap();
        set_deadline(&ctx, AssignmentDeadlineType::SoftDeadline, 60).await;
        sign_in_as(&mut request, &ctx, "student01").await;
        let url = format!("{WORK}/submit");
        let good = ("attachments", Some("ok.py"), "x = 1");
        let code = ("code_submission", None, "my code");
        let huge = "x".repeat(250_000);
        for (bad, message) in [
            (("attachments", Some("run.exe"), "MZ"), "not an accepted"),
            (("attachments", Some("empty.py"), ""), "is empty"),
            (("attachments", Some("../a.py"), "x"), "Rename it"),
            (("attachments", Some("big.py"), huge.as_str()), "too large"),
        ] {
            // The good file must not get through on its own.
            let response = upload!(request, &url, &[code, good, bad]);
            assert_eq!(response.status_code(), StatusCode::BAD_REQUEST);
            let html = response.text();
            assert!(html.contains(message), "expected {message:?}");
            assert!(html.contains(">my code</textarea>"));
        }
        let nothing = [
            ("code_submission", None, "  "),
            ("attachments", Some(""), ""),
        ];
        let response = upload!(request, &url, &nothing);
        assert_eq!(response.status_code(), StatusCode::BAD_REQUEST);
        assert!(response.text().contains("attach at least one file"));
        assert!(submitted(&ctx, STUDENT).await.is_empty());
    })
    .await;
}

#[tokio::test]
#[serial]
async fn deadline_closes_or_marks_late() {
    request::<App, _, _>(|mut request, ctx| async move {
        seed::<App>(&ctx).await.unwrap();
        let url = format!("{WORK}/submit");
        let parts = [("attachments", Some("main.py"), "x = 1")];
        set_deadline(&ctx, AssignmentDeadlineType::HardCutoff, -5).await;
        // student01 has an extension, student02 does not.
        let later = (Utc::now() + Duration::minutes(60)).into();
        assignment_student_extensions::Model::grant(
            &ctx.db, ASSIGNMENT, STUDENT, later, INSTRUCTOR,
        )
        .await
        .unwrap();

        sign_in_as(&mut request, &ctx, "student02").await;
        let html = request.get(WORK).await.text();
        assert!(html.contains("This assignment is closed.") && !html.contains("<textarea"));
        let response = upload!(request, &url, &parts);
        assert_eq!(response.status_code(), StatusCode::BAD_REQUEST);
        assert!(submitted(&ctx, OTHER_STUDENT).await.is_empty());

        sign_in_as(&mut request, &ctx, "student01").await;
        let response = upload!(request, &url, &parts);
        assert_eq!(response.status_code(), StatusCode::SEE_OTHER);
        assert!(!request.get(WORK).await.text().contains("Late submission"));

        set_deadline(&ctx, AssignmentDeadlineType::SoftDeadline, -5).await;
        sign_in_as(&mut request, &ctx, "student02").await;
        let response = upload!(request, &url, &parts);
        assert_eq!(response.status_code(), StatusCode::SEE_OTHER);
        assert!(request.get(WORK).await.text().contains("Late submission"));

        // The instructor sees the same thing.
        sign_in_as(&mut request, &ctx, "instructor01").await;
        let history = |student: &str| format!("{TEACH}/students/{student}/submissions");
        let html = request.get(&history(STUDENT01)).await.text();
        assert!(html.contains("main.py") && html.contains("1 file<"));
        assert!(!html.contains("Late submission"));
        let other = "00000000-0000-0000-0000-000000000007";
        let html = request.get(&history(other)).await.text();
        assert!(html.contains("Late submission"));
        let ta = "00000000-0000-0000-0000-000000000005";
        let response = request.get(&history(ta)).await;
        assert_eq!(response.status_code(), StatusCode::NOT_FOUND);
        for login in ["ta01", "student01"] {
            sign_in_as(&mut request, &ctx, login).await;
            let response = request.get(&history(STUDENT01)).await;
            assert_eq!(response.status_code(), StatusCode::FORBIDDEN);
        }
    })
    .await;
}

#[tokio::test]
#[serial]
async fn only_students_of_the_class_can_submit_and_only_its_teacher_can_attach() {
    request::<App, _, _>(|mut request, ctx| async move {
        seed::<App>(&ctx).await.unwrap();
        set_deadline(&ctx, AssignmentDeadlineType::SoftDeadline, 60).await;
        let submit = format!("{WORK}/submit");
        let attach = format!("{TEACH}/attachments");
        let parts = [("attachments", Some("main.py"), "x = 1")];
        for login in ["admin01", "instructor01", "ta01"] {
            sign_in_as(&mut request, &ctx, login).await;
            let response = upload!(request, &submit, &parts);
            assert_eq!(response.status_code(), StatusCode::FORBIDDEN, "{login}");
        }
        for login in ["student01", "ta01"] {
            sign_in_as(&mut request, &ctx, login).await;
            let response = upload!(request, &attach, &parts);
            assert_eq!(response.status_code(), StatusCode::FORBIDDEN, "{login}");
        }
        // A student who was removed from the class.
        let member = Membership::find_for(&ctx.db, 1, OTHER_STUDENT).await;
        member.unwrap().unwrap().delete(&ctx.db).await.unwrap();
        sign_in_as(&mut request, &ctx, "student02").await;
        let response = upload!(request, &submit, &parts);
        assert_eq!(response.status_code(), StatusCode::FORBIDDEN);

        request.clear_cookies();
        for url in [&submit, &attach] {
            let response = upload!(request, url, &parts);
            assert_eq!(response.status_code(), StatusCode::UNAUTHORIZED);
        }
        let any = uploaded_files::Entity::find().one(&ctx.db).await.unwrap();
        assert!(any.is_none());
    })
    .await;
}

#[tokio::test]
#[serial]
async fn files_reach_only_the_people_they_are_for() {
    request::<App, _, _>(|mut request, ctx| async move {
        seed::<App>(&ctx).await.unwrap();
        set_deadline(&ctx, AssignmentDeadlineType::SoftDeadline, 60).await;
        sign_in_as(&mut request, &ctx, "student01").await;
        let parts = [("attachments", Some("main.py"), "x = 1")];
        upload!(request, &format!("{WORK}/submit"), &parts);
        sign_in_as(&mut request, &ctx, "instructor01").await;
        let parts = [("attachments", Some("guide.pdf"), "read me")];
        let response = upload!(request, &format!("{TEACH}/attachments"), &parts);
        assert_eq!(response.status_code(), StatusCode::SEE_OTHER);

        let work = submitted(&ctx, STUDENT).await.remove(0);
        let handouts = Attachment::list_handouts(&ctx.db, ASSIGNMENT).await;
        let guide = handouts.unwrap().remove(0).1;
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
        for (login, reads_work, reads_guide) in [
            ("student01", true, true),
            ("student02", false, true),
            ("ta01", false, true),
            ("instructor01", true, true),
            ("admin01", true, true),
            ("rival", false, false),
            // A student outside the class.
            ("user1@example.com", false, false),
        ] {
            sign_in_as(&mut request, &ctx, login).await;
            for (file, allowed) in [(&work, reads_work), (&guide, reads_guide)] {
                let response = request.get(&format!("/ui/files/{}", file.pid)).await;
                let expected = if allowed {
                    StatusCode::OK
                } else {
                    StatusCode::NOT_FOUND
                };
                let name = &file.original_name;
                assert_eq!(response.status_code(), expected, "{login} {name}");
            }
        }
        request.clear_cookies();
        let response = request.get(&format!("/ui/files/{}", guide.pid)).await;
        assert_eq!(response.status_code(), StatusCode::UNAUTHORIZED);

        // Becoming the class's TA does not publish what someone submitted.
        let member = Membership::find_for(&ctx.db, 1, STUDENT).await;
        let member = member.unwrap().unwrap().into_active_model();
        let role = ClassMembershipRole::Ta;
        member.change_role(&ctx.db, role).await.unwrap();
        sign_in_as(&mut request, &ctx, "student02").await;
        let html = request.get(WORK).await.text();
        assert!(html.contains("guide.pdf") && !html.contains("main.py"));

        // Removing the handout removes what was stored; a submission stays.
        sign_in_as(&mut request, &ctx, "instructor01").await;
        let html = request.get(&format!("{TEACH}/edit")).await.text();
        assert!(html.contains("guide.pdf") && !html.contains("main.py"));
        let remove =
            |file: &uploaded_files::Model| format!("{TEACH}/attachments/{}/delete", file.pid);
        let response = request.post(&remove(&work)).await;
        assert_eq!(response.status_code(), StatusCode::NOT_FOUND);
        let response = request.post(&remove(&guide)).await;
        assert_eq!(response.status_code(), StatusCode::SEE_OTHER);
        for (file, kept) in [(&work, true), (&guide, false)] {
            let path = Path::new(&file.storage_path);
            assert_eq!(ctx.storage.exists(path).await.unwrap(), kept);
        }
    })
    .await;
}

#[tokio::test]
#[serial]
async fn api_serves_files_and_deleting_their_assignment_or_class_removes_them() {
    request::<App, _, _>(|mut request, ctx| async move {
        seed::<App>(&ctx).await.unwrap();
        let class = "/api/classes/20000000-0000-0000-0000-000000000001";
        let assignment = "/api/assignments/40000000-0000-0000-0000-000000000001";
        let other = "/ui/students/assignments/40000000-0000-0000-0000-000000000002";
        let another_class = "/ui/students/assignments/40000000-0000-0000-0000-000000000003";
        sign_in_as(&mut request, &ctx, "student01").await;
        let parts = [("attachments", Some("main.py"), "x = 1")];
        for page in [WORK, other, another_class] {
            upload!(request, &format!("{page}/submit"), &parts);
        }
        request.clear_cookies();
        let files = uploaded_files::Entity::find().all(&ctx.db).await.unwrap();
        assert_eq!(files.len(), 3);

        let path = format!("/api/files/{}", submitted(&ctx, STUDENT).await[0].pid);
        for (login, expected) in [
            ("student01", StatusCode::OK),
            ("instructor01", StatusCode::OK),
            ("student02", StatusCode::NOT_FOUND),
        ] {
            let (_, (name, value)) = api_login(&request, &ctx, login).await;
            let response = request.get(&path).add_header(name, value).await;
            assert_eq!(response.status_code(), expected, "{login}");
        }
        let response = request.get(&path).await;
        assert_eq!(response.status_code(), StatusCode::UNAUTHORIZED);

        for (path, left) in [(assignment, 2), (class, 1)] {
            let (status, _) =
                call(&request, &ctx, "instructor01", Method::DELETE, path, None).await;
            assert_eq!(status, StatusCode::NO_CONTENT);
            let kept = uploaded_files::Entity::find().all(&ctx.db).await.unwrap();
            assert_eq!(kept.len(), left);
            for file in &files {
                let stored = ctx.storage.exists(Path::new(&file.storage_path)).await;
                assert_eq!(stored.unwrap(), kept.iter().any(|k| k.id == file.id));
            }
        }
    })
    .await;
}
