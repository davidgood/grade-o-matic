//! Submitting to an assignment that is graded automatically.
use axum::http::StatusCode;
use grade_o_matic::{
    app::App,
    models::{
        GradingStatus,
        assignment_grading_configs::{ActiveModel, Model as Config, PythonCase, PythonSuite},
        grading_jobs::{self, Model as Job},
    },
};
use loco_rs::{TestServer, app::AppContext, testing::prelude::*};
use sea_orm::{ActiveModelTrait, ActiveValue::Set, EntityTrait, IntoActiveModel};
use serial_test::serial;

use super::prepare_data::sign_in_as;

const ASSIGNMENT: &str = "/ui/students/assignments/40000000-0000-0000-0000-000000000001";
const HISTORY: &str = "/ui/instructors/assignments/40000000-0000-0000-0000-000000000001\
                       /students/00000000-0000-0000-0000-000000000006/submissions";

/// Grades assignment 1, where programs must print the square of their input.
async fn grade_squares(ctx: &AppContext, image: Option<String>) {
    let case = |stdin: &str, stdout: &str| PythonCase {
        stdin: stdin.to_string(),
        stdout: stdout.to_string(),
    };
    let suite = PythonSuite {
        entrypoint: "main.py".to_string(),
        cases: vec![case("3\n", "9\n"), case("-4\n", "16\n")],
    };
    Config::save_suite(&ctx.db, 1, &suite).await.unwrap();
    let config = Config::find_for_assignment(&ctx.db, 1).await.unwrap();
    let mut config: ActiveModel = config.unwrap().into_active_model();
    config.enabled = Set(true);
    config.runtime_image = Set(image);
    config.update(&ctx.db).await.unwrap();
}

async fn submit(request: &TestServer, files: &[(&str, &str)]) -> (StatusCode, String) {
    let boundary = "test-boundary";
    let mut body = String::new();
    for (name, source) in files {
        body += &format!(
            "--{boundary}\r\nContent-Disposition: form-data; name=\"attachments\"; \
             filename=\"{name}\"\r\nContent-Type: text/x-python\r\n\r\n{source}\r\n"
        );
    }
    body += &format!("--{boundary}--\r\n");
    let response = request
        .post(&format!("{ASSIGNMENT}/submit"))
        .content_type(&format!("multipart/form-data; boundary={boundary}"))
        .bytes(body.into())
        .await;
    (response.status_code(), response.text())
}

#[tokio::test]
#[serial]
async fn graded_submissions_are_checked_and_their_results_kept_private() {
    request::<App, _, _>(|mut request, ctx| async move {
        seed::<App>(&ctx).await.unwrap();
        sign_in_as(&mut request, &ctx, "student01").await;
        let (status, _) = submit(&request, &[("notes.txt", "hi")]).await;
        assert_eq!(status, StatusCode::SEE_OTHER);
        let html = request.get(ASSIGNMENT).await.text();
        assert!(html.contains("code_submission") && !html.contains("Autograding Results"));

        // Without an image the job fails at once, which needs no Docker.
        grade_squares(&ctx, None).await;
        let html = request.get(ASSIGNMENT).await.text();
        assert!(html.contains("one grading attempt") && !html.contains("code_submission"));
        for files in [
            vec![("notes.txt", "hi")],
            vec![("helper.py", "x = 1")],
            vec![("main.py", "pass"), ("main.py", "pass")],
            vec![("main.py", "pass"), ("data.csv", "1,2")],
        ] {
            let (status, html) = submit(&request, &files).await;
            assert_eq!(status, StatusCode::BAD_REQUEST, "{files:?}");
            assert!(html.contains("Python files, including main.py"));
        }
        let jobs = grading_jobs::Entity::find().all(&ctx.db).await.unwrap();
        assert!(jobs.is_empty());

        let files = [("main.py", "import helper"), ("helper.py", "x = 1")];
        let (status, _) = submit(&request, &files).await;
        assert_eq!(status, StatusCode::SEE_OTHER);
        let (job, names) = Job::list_for_student(&ctx.db, 1, 6)
            .await
            .unwrap()
            .remove(0);
        assert_eq!(names, ["helper.py", "main.py"]);
        assert_eq!(job.status, GradingStatus::Failed);

        let html = request.get(ASSIGNMENT).await.text();
        assert!(html.contains("Grading error") && html.contains("helper.py, main.py"));
        // The reason is for the log: it can name things students should not see.
        assert!(!html.contains("GRADER_SANDBOX_IMAGE"));
        sign_in_as(&mut request, &ctx, "student02").await;
        let html = request.get(ASSIGNMENT).await.text();
        assert!(!html.contains("Autograding Results"));
        sign_in_as(&mut request, &ctx, "instructor01").await;
        assert!(request.get(HISTORY).await.text().contains("Grading error"));
    })
    .await;
}

/// Runs real containers:
/// `GRADER_SANDBOX_IMAGE=python@sha256:… cargo test -- --ignored`
#[tokio::test]
#[serial]
#[ignore = "requires Docker and a pulled Python image in GRADER_SANDBOX_IMAGE"]
async fn programs_run_in_docker_and_cannot_cheat_or_escape() {
    request::<App, _, _>(|mut request, ctx| async move {
        seed::<App>(&ctx).await.unwrap();
        grade_squares(&ctx, std::env::var("GRADER_SANDBOX_IMAGE").ok()).await;
        sign_in_as(&mut request, &ctx, "student01").await;
        // Answers only if `check` holds, so a pass means the sandbox held.
        let only_if = |check: &str| {
            format!("import os, subprocess\ndef check():\n{check}\nif check(): print(int(input()) ** 2)\n")
        };
        let blocked = |attempt: &str| {
            only_if(&format!(
                "    try:\n        {attempt}\n    except Exception: return True\n    return False"
            ))
        };
        let square = "from helper import square\nprint(square(int(input())))\n";
        let helper = ("helper.py", "def square(n):\n    return n * n\n");
        let programs = [
            ("right", square.to_string(), 2),
            ("half right", "print(int(input()) * 3)".to_string(), 1),
            ("crashes after answering", format!("{square}raise SystemExit(125)"), 0),
            ("extra space", "print(int(input()) ** 2, '')".to_string(), 0),
            ("never ends", "while True: pass".to_string(), 0),
            ("floods", "while True: print('x' * 1000)".to_string(), 0),
            ("eats memory", "x = bytearray(10 ** 9)\nprint(int(input()) ** 2)".to_string(), 0),
            ("not root", only_if("    return os.getuid() == 65534"), 2),
            ("no network", blocked("import socket; socket.create_connection(('1.1.1.1', 53), 2)"), 2),
            ("read-only", blocked("open('/usr/local/x', 'w')"), 2),
            ("nothing executable", blocked("open('/work/x', 'w').write('#!/bin/sh'); os.chmod('/work/x', 0o755); subprocess.run(['/work/x'], check=True)"), 2),
            ("no secrets", only_if("    return not any(k.startswith(('GRADER', 'DATABASE', 'LOCO')) for k in os.environ)"), 2),
            ("few processes", blocked("[subprocess.Popen(['sleep', '9']) for _ in range(40)]"), 2),
        ];
        let mut job_ids = Vec::new();
        for (name, source, expected) in &programs {
            let (status, _) = submit(&request, &[("main.py", source), helper]).await;
            assert_eq!(status, StatusCode::SEE_OTHER, "{name}");
            let (job, _) = Job::list_for_student(&ctx.db, 1, 6).await.unwrap().remove(0);
            let summary = format!("{expected} of 2 tests passed.");
            assert_eq!(job.result_summary, Some(summary), "{name}");
            job_ids.push(job.pid.to_string());
        }
        let filter = format!("name=^/grade-o-matic-({})-", job_ids.join("|"));
        let left = std::process::Command::new("docker")
            .args(["container", "ls", "-aq", "--filter", &filter])
            .output()
            .unwrap();
        assert!(left.status.success(), "could not list grading containers");
        assert!(left.stdout.is_empty(), "containers were left behind");
    })
    .await;
}
