use grade_o_matic::{
    app::App,
    models::{
        GradingStatus,
        assignment_attachments::Model as Attachment,
        assignment_grading_configs::{Model as Config, PythonCase, PythonSuite},
        grading_jobs::Model as Job,
        uploaded_files::NewFile,
    },
};
use loco_rs::testing::prelude::*;
use sea_orm::{DatabaseConnection, TransactionTrait};
use serial_test::serial;

const IMAGE: &str = "python@sha256:one";

fn suite(expected: &str) -> PythonSuite {
    PythonSuite {
        entrypoint: "main.py".to_string(),
        cases: vec![PythonCase {
            stdin: "3\n".to_string(),
            stdout: expected.to_string(),
        }],
    }
}

fn file(name: &str) -> NewFile {
    NewFile {
        original_name: name.to_string(),
        storage_path: format!("uploads/{}", uuid::Uuid::new_v4()),
        content_type: "text/x-python".to_string(),
        file_size: 4,
    }
}

/// Assignment 1, as student01.
async fn submit(db: &DatabaseConnection) -> Option<Job> {
    let files = [file("main.py"), file("helper.py")];
    Attachment::add_files(db, 1, &files, 6, true).await.unwrap()
}

/// A finished reference run by instructor01.
async fn reference_run(db: &DatabaseConnection, passed: Option<usize>) {
    let txn = db.begin().await.unwrap();
    let job = Job::create_for(&txn, 1, 4, &[], true).await.unwrap();
    txn.commit().await.unwrap();
    let id = job.unwrap().id;
    let job = Job::claim(db, id, Some(IMAGE)).await.unwrap().unwrap();
    assert!(job.finish(db, passed).await.unwrap());
}

#[tokio::test]
#[serial]
async fn a_suite_is_switched_on_only_after_a_passing_reference_run() {
    let boot = boot_test::<App>().await.unwrap();
    seed::<App>(&boot.app_context).await.unwrap();
    let db = &boot.app_context.db;
    let config = || async { Config::find_for_assignment(db, 1).await.unwrap().unwrap() };

    assert!(!Config::enable(db, 1).await.unwrap());
    assert!(submit(db).await.is_none(), "no suite, no grading");
    Config::save_suite(db, 1, &suite("9\n")).await.unwrap();
    assert!(
        Config::save_suite(
            db,
            1,
            &PythonSuite {
                cases: vec![],
                ..suite("")
            }
        )
        .await
        .is_err()
    );
    assert!(submit(db).await.is_none(), "not switched on yet");

    for passed in [None, Some(0)] {
        reference_run(db, passed).await;
        assert!(!Config::enable(db, 1).await.unwrap());
    }
    reference_run(db, Some(1)).await;
    assert!(Config::enable(db, 1).await.unwrap());
    assert_eq!(config().await.runtime_image.as_deref(), Some(IMAGE));
    let job = submit(db).await.unwrap();
    assert_eq!(job.status, GradingStatus::Queued);
    assert_eq!(job.runtime_image.as_deref(), Some(IMAGE));

    // Saving the same suite changes nothing; another one starts over.
    Config::save_suite(db, 1, &suite("9\n")).await.unwrap();
    assert!(config().await.enabled);
    Config::save_suite(db, 1, &suite("10\n")).await.unwrap();
    assert!(!config().await.enabled && config().await.runtime_image.is_none());
    assert!(!Config::enable(db, 1).await.unwrap());
    // The submission already made keeps the tests it was made for.
    let image = Some("python@sha256:other");
    let job = Job::claim(db, job.id, image).await.unwrap().unwrap();
    assert_eq!(job.python_suite().unwrap(), suite("9\n"));
    assert_eq!(job.runtime_image.as_deref(), Some(IMAGE));

    Config::save_suite(db, 1, &suite("9\n")).await.unwrap();
    assert!(Config::enable(db, 1).await.unwrap());
    assert!(Config::disable(db, 1).await.unwrap());
    assert!(submit(db).await.is_none());

    // Reference runs are not the student's results, nor anyone's.
    let results = Job::list_for_student(db, 1, 6).await.unwrap();
    assert_eq!(results.len(), 1);
    assert_eq!(results[0].1, ["helper.py", "main.py"]);
    assert!(Job::list_for_student(db, 1, 4).await.unwrap().is_empty());
}

#[tokio::test]
#[serial]
async fn only_the_latest_attempt_publishes_and_only_once() {
    let boot = boot_test::<App>().await.unwrap();
    seed::<App>(&boot.app_context).await.unwrap();
    let db = &boot.app_context.db;
    Config::save_suite(db, 1, &suite("9\n")).await.unwrap();
    reference_run(db, Some(1)).await;
    Config::enable(db, 1).await.unwrap();
    let id = submit(db).await.unwrap().id;

    // The first worker dies, or is taken for dead, and the job is run again.
    let first = Job::claim(db, id, None).await.unwrap().unwrap();
    let second = Job::claim(db, id, None).await.unwrap().unwrap();
    assert_eq!((first.attempt_count, second.attempt_count), (1, 2));
    assert_eq!(first.started_at, second.started_at);
    assert!(!first.finish(db, Some(0)).await.unwrap());
    assert!(second.finish(db, Some(1)).await.unwrap());
    assert!(!second.finish(db, None).await.unwrap());
    assert!(Job::claim(db, id, None).await.unwrap().is_none());

    let (job, _) = Job::list_for_student(db, 1, 6).await.unwrap().remove(0);
    assert_eq!(job.status, GradingStatus::Completed);
    assert_eq!(job.result_summary.as_deref(), Some("1 of 1 tests passed."));
    assert_eq!(job.all_tests_passed, Some(true));
}
