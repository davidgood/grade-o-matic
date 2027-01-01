use grade_o_matic::{
    app::App,
    models::{
        AssignmentDeadlineType,
        assignment_attachments::{self, Model as Attachment},
        assignment_student_extensions as extensions,
        assignments::{self, AssignmentParams, StudentAssignment},
        uploaded_files::{self, NewFile},
    },
};
use loco_rs::testing::prelude::*;
use sea_orm::{
    DatabaseConnection, EntityTrait, IntoActiveModel, ModelTrait, prelude::DateTimeWithTimeZone,
};
use serial_test::serial;

const INTRO_TO_RUST: i64 = 1;
const OWNERSHIP: i64 = 1;
const ERROR_HANDLING: i64 = 2;
const INSTRUCTOR: i64 = 4;
const STUDENT: i64 = 6;
const OTHER_STUDENT: i64 = 7;

fn at(time: &str) -> DateTimeWithTimeZone {
    DateTimeWithTimeZone::parse_from_rfc3339(time).unwrap()
}

fn params(title: &str) -> AssignmentParams {
    AssignmentParams {
        title: title.to_string(),
        description: None,
        due_at: None,
        deadline_type: AssignmentDeadlineType::HardCutoff,
        points: Some(10),
    }
}

async fn find(db: &DatabaseConnection, id: i64) -> assignments::Model {
    assignments::Entity::find_by_id(id)
        .one(db)
        .await
        .unwrap()
        .unwrap()
}

fn new_file(user_id: i64, name: &str) -> NewFile {
    NewFile {
        original_name: name.to_string(),
        storage_path: format!("{user_id}/{name}"),
        content_type: "text/x-python".to_string(),
        file_size: 12,
    }
}

#[tokio::test]
#[serial]
async fn can_create_update_and_list_assignments() {
    let boot = boot_test::<App>().await.unwrap();
    seed::<App>(&boot.app_context).await.unwrap();
    let db = &boot.app_context.db;

    let created = assignments::Model::create(db, INTRO_TO_RUST, &params("Traits"), INSTRUCTOR)
        .await
        .unwrap();
    assert!(
        assignments::Model::create(db, INTRO_TO_RUST, &params(" "), INSTRUCTOR)
            .await
            .is_err()
    );
    let pid = created.pid;
    created
        .into_active_model()
        .update_details(db, &params("Traits and Generics"), INSTRUCTOR)
        .await
        .unwrap();
    let found = assignments::Model::find_by_pid(db, pid).await.unwrap();
    assert_eq!(found.title, "Traits and Generics");
    assert_eq!(found.deadline_type, AssignmentDeadlineType::HardCutoff);

    let listed = assignments::Model::list_for_class(db, INTRO_TO_RUST)
        .await
        .unwrap();
    let titles: Vec<_> = listed.iter().map(|a| a.title.as_str()).collect();
    assert_eq!(
        titles,
        [
            "Ownership and Borrowing",
            "Error Handling",
            "Traits and Generics"
        ]
    );
}

#[tokio::test]
#[serial]
async fn extension_changes_only_that_students_due_date() {
    let boot = boot_test::<App>().await.unwrap();
    seed::<App>(&boot.app_context).await.unwrap();
    let db = &boot.app_context.db;
    let first = at("2027-02-20T12:00:00Z");
    let second = at("2027-03-01T12:00:00Z");

    let granted = extensions::Model::grant(db, OWNERSHIP, STUDENT, first, INSTRUCTOR)
        .await
        .unwrap();
    let replaced = extensions::Model::grant(db, OWNERSHIP, STUDENT, second, 3)
        .await
        .unwrap();
    assert_eq!(replaced.id, granted.id);
    assert_eq!(replaced.created_by, Some(INSTRUCTOR));
    assert_eq!(replaced.modified_by, Some(3));
    let all = extensions::Model::list_for_assignment(db, OWNERSHIP)
        .await
        .unwrap();
    assert_eq!(all.len(), 1);

    let original = find(db, OWNERSHIP).await;
    let extended = original.clone().for_student(db, STUDENT).await.unwrap();
    assert_eq!(extended.effective_due_at(), Some(second));
    let other = original
        .clone()
        .for_student(db, OTHER_STUDENT)
        .await
        .unwrap();
    assert_eq!(other.effective_due_at(), original.due_at);

    // The extension pushes this one past "Error Handling" for that student only.
    let order = |rows: Vec<StudentAssignment>| -> Vec<i64> {
        rows.into_iter().map(|row| row.assignment.id).collect()
    };
    let list = |student| assignments::Model::list_for_student(db, INTRO_TO_RUST, student);
    assert_eq!(
        order(list(STUDENT).await.unwrap()),
        [ERROR_HANDLING, OWNERSHIP]
    );
    assert_eq!(
        order(list(OTHER_STUDENT).await.unwrap()),
        [OWNERSHIP, ERROR_HANDLING]
    );

    let enrolled = assignments::Model::list_enrolled(db, STUDENT)
        .await
        .unwrap();
    let enrolled: Vec<_> = enrolled
        .iter()
        .map(|(class, row)| (class.title.as_str(), row.assignment.id))
        .collect();
    assert_eq!(
        enrolled,
        [
            ("Web Systems", 3),
            ("Intro to Rust", ERROR_HANDLING),
            ("Intro to Rust", OWNERSHIP),
        ]
    );

    let revoke = || extensions::Model::revoke(db, OWNERSHIP, STUDENT);
    assert!(revoke().await.unwrap());
    assert!(!revoke().await.unwrap());
}

#[tokio::test]
#[serial]
async fn deadline_type_decides_between_closed_and_late() {
    let boot = boot_test::<App>().await.unwrap();
    seed::<App>(&boot.app_context).await.unwrap();
    let db = &boot.app_context.db;
    let due = at("2027-02-01T23:59:00Z");
    let after = at("2027-02-01T23:59:01Z");

    let mut row = StudentAssignment {
        assignment: find(db, OWNERSHIP).await,
        extension_due_at: None,
    };
    assert_eq!(row.effective_due_at(), Some(due));
    assert!(row.accepts_submission_at(after));
    assert!(row.is_late(after));
    assert!(!row.is_late(due), "exactly on time is not late");

    row.assignment.deadline_type = AssignmentDeadlineType::HardCutoff;
    assert!(row.accepts_submission_at(due));
    assert!(!row.accepts_submission_at(after));
    assert!(!row.is_late(after));

    row.extension_due_at = Some(at("2027-02-03T00:00:00Z"));
    assert!(row.accepts_submission_at(after));

    row.extension_due_at = None;
    row.assignment.due_at = None;
    assert!(row.accepts_submission_at(after));
}

#[tokio::test]
#[serial]
async fn keeps_handouts_and_submissions_apart() {
    let boot = boot_test::<App>().await.unwrap();
    seed::<App>(&boot.app_context).await.unwrap();
    let db = &boot.app_context.db;
    let add = |name: &'static str, user, is_submission| async move {
        let files = [new_file(user, name)];
        Attachment::add_files(db, OWNERSHIP, &files, user, is_submission)
            .await
            .unwrap();
    };
    add("main.py", STUDENT, true).await;
    add("other.py", OTHER_STUDENT, true).await;
    add("guide.pdf", INSTRUCTOR, false).await;

    let submitted = Attachment::list_submitted(db, OWNERSHIP, STUDENT)
        .await
        .unwrap();
    assert_eq!(submitted.len(), 1);
    assert_eq!(submitted[0].1.original_name, "main.py");
    let handouts = Attachment::list_handouts(db, OWNERSHIP).await.unwrap();
    assert_eq!(handouts.len(), 1);
    assert_eq!(handouts[0].1.original_name, "guide.pdf");
    let counts = Attachment::count_handouts(db, [OWNERSHIP, ERROR_HANDLING])
        .await
        .unwrap();
    assert_eq!(counts.get(&OWNERSHIP), Some(&1));
    assert_eq!(counts.get(&ERROR_HANDLING), None);

    // Only a handout of this very assignment can be removed.
    let remove = |assignment, pid| Attachment::remove_handout(db, assignment, pid);
    assert!(remove(OWNERSHIP, submitted[0].1.pid).await.is_err());
    assert!(remove(ERROR_HANDLING, handouts[0].1.pid).await.is_err());
    remove(OWNERSHIP, handouts[0].1.pid).await.unwrap();
    let left = Attachment::list_handouts(db, OWNERSHIP).await.unwrap();
    assert!(left.is_empty());
    assert!(
        uploaded_files::Model::find_by_pid(db, submitted[0].1.pid)
            .await
            .is_ok()
    );
}

#[tokio::test]
#[serial]
async fn adding_files_is_all_or_nothing() {
    let boot = boot_test::<App>().await.unwrap();
    seed::<App>(&boot.app_context).await.unwrap();
    let db = &boot.app_context.db;
    // The storage path is unique, so the second file fails.
    let files = [new_file(STUDENT, "a.py"), new_file(STUDENT, "a.py")];
    assert!(
        Attachment::add_files(db, OWNERSHIP, &files, STUDENT, true)
            .await
            .is_err()
    );
    let recorded = uploaded_files::Entity::find().one(db).await.unwrap();
    assert!(recorded.is_none());
}

#[tokio::test]
#[serial]
async fn deleting_an_assignment_removes_its_extensions_and_attachments() {
    let boot = boot_test::<App>().await.unwrap();
    seed::<App>(&boot.app_context).await.unwrap();
    let db = &boot.app_context.db;
    let files = [new_file(STUDENT, "main.py")];
    Attachment::add_files(db, OWNERSHIP, &files, STUDENT, true)
        .await
        .unwrap();
    extensions::Model::grant(
        db,
        OWNERSHIP,
        STUDENT,
        at("2027-03-01T12:00:00Z"),
        INSTRUCTOR,
    )
    .await
    .unwrap();

    find(db, OWNERSHIP).await.delete(db).await.unwrap();
    assert!(extensions::Entity::find().one(db).await.unwrap().is_none());
    assert!(
        assignment_attachments::Entity::find()
            .one(db)
            .await
            .unwrap()
            .is_none()
    );
}
