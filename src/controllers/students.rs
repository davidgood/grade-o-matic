//! What students see: their classes and assignments, and handing in work.
use chrono::Utc;
use loco_rs::prelude::*;
use serde::Deserialize;

use super::{
    files::{self, Upload, UploadedFile},
    guards::{forbidden, Student},
};
use crate::{
    models::{
        assignment_attachments::Model as Attachment,
        assignment_grading_configs::{Model as GradingConfig, PythonSuite},
        assignments::{self, StudentAssignment},
        class_memberships, classes,
        grading_jobs::Model as GradingJob,
        users,
    },
    views::{
        assignments::{FileView, GradingResultView, StudentAssignmentView, SubmissionView},
        classes::ClassView,
        layout::{invalid, page},
    },
};

#[debug_handler]
async fn my_classes(
    Student(user): Student,
    State(ctx): State<AppContext>,
    ViewEngine(v): ViewEngine<TeraView>,
) -> Result<Response> {
    let classes: Vec<_> = classes::Model::list_for_member(&ctx.db, user.id)
        .await?
        .iter()
        .map(|class| ClassView::new(class, &user))
        .collect();
    let data = data!({ "classes": classes });
    page(&v, &user, "classes/student_index.html", "My Classes", data)
}

#[debug_handler]
async fn my_assignments(
    Student(user): Student,
    State(ctx): State<AppContext>,
    ViewEngine(v): ViewEngine<TeraView>,
) -> Result<Response> {
    let assignments: Vec<_> = assignments::Model::list_enrolled(&ctx.db, user.id)
        .await?
        .iter()
        .map(|(class, row)| StudentAssignmentView::new(class, row))
        .collect();
    let data = data!({ "assignments": assignments });
    let template = "assignments/student_index.html";
    page(&v, &user, template, "My Assignments", data)
}

/// The assignment as this student has it, if they are in its class.
async fn find_assigned(
    ctx: &AppContext,
    user: &users::Model,
    pid: Uuid,
) -> Result<(classes::Model, StudentAssignment)> {
    let assignment = assignments::Model::find_by_pid(&ctx.db, pid).await?;
    let class_id = assignment.class_id;
    if class_memberships::Model::find_for(&ctx.db, class_id, user.id)
        .await?
        .is_none()
    {
        return forbidden("you are not in this class");
    }
    let class = classes::Entity::find_by_id(class_id)
        .one(&ctx.db)
        .await?
        .ok_or(Error::NotFound)?;
    Ok((class, assignment.for_student(&ctx.db, user.id).await?))
}

/// The tests submissions must fit, if this assignment is graded automatically.
async fn grading_suite(ctx: &AppContext, assignment_id: i64) -> Result<Option<PythonSuite>> {
    let config = GradingConfig::find_for_assignment(&ctx.db, assignment_id).await?;
    let config = config.filter(|config| config.enabled);
    Ok(config.map(|config| config.python_suite()).transpose()?)
}

/// What the page says about the submission just made.
#[derive(Default)]
struct Outcome<'a> {
    submitted: bool,
    error: &'a str,
    /// Code that was pasted but not accepted, so it is not lost.
    code: &'a str,
}

async fn assignment_page(
    ctx: &AppContext,
    v: &TeraView,
    user: &users::Model,
    class: &classes::Model,
    row: &StudentAssignment,
    outcome: Outcome<'_>,
) -> Result<Response> {
    let id = row.assignment.id;
    let handouts: Vec<_> = Attachment::list_handouts(&ctx.db, id)
        .await?
        .iter()
        .map(|(attachment, file)| FileView::new(attachment, file))
        .collect();
    let submissions: Vec<_> = Attachment::list_submitted(&ctx.db, id, user.id)
        .await?
        .iter()
        .map(|(attachment, file)| SubmissionView::new(row, attachment, file))
        .collect();
    let grading_results: Vec<_> = GradingJob::list_for_student(&ctx.db, id, user.id)
        .await?
        .iter()
        .map(|(job, file_names)| GradingResultView::new(job, file_names))
        .collect();
    let data = data!({
        "assignment": StudentAssignmentView::new(class, row),
        "is_open": row.accepts_submission_at(Utc::now().into()),
        "handouts": handouts,
        "submissions": submissions,
        "grading_enabled": grading_suite(ctx, id).await?.is_some(),
        "grading_results": grading_results,
        "submitted": outcome.submitted,
        "error": outcome.error,
        "code": outcome.code,
    });
    let template = "assignments/student_detail.html";
    page(v, user, template, &row.assignment.title, data)
}

#[derive(Debug, Deserialize)]
struct ShowParams {
    submitted: Option<String>,
}

#[debug_handler]
async fn assignment(
    Student(user): Student,
    State(ctx): State<AppContext>,
    ViewEngine(v): ViewEngine<TeraView>,
    Path(pid): Path<Uuid>,
    Query(params): Query<ShowParams>,
) -> Result<Response> {
    let (class, row) = find_assigned(&ctx, &user, pid).await?;
    let outcome = Outcome {
        submitted: params.submitted.as_deref() == Some("1"),
        ..Default::default()
    };
    assignment_page(&ctx, &v, &user, &class, &row, outcome).await
}

#[debug_handler]
async fn submit(
    Student(user): Student,
    State(ctx): State<AppContext>,
    ViewEngine(v): ViewEngine<TeraView>,
    Path(pid): Path<Uuid>,
    multipart: Multipart,
) -> Result<Response> {
    let (class, row) = find_assigned(&ctx, &user, pid).await?;
    let Upload {
        mut files,
        code,
        error,
    } = files::read_upload(&ctx, multipart).await?;
    let now = Utc::now();
    if !code.trim().is_empty() {
        files.push(UploadedFile {
            name: format!("code-submission-{}.txt", now.timestamp_millis()),
            content_type: "text/plain".to_string(),
            data: code.clone().into(),
        });
    }
    let error = if !row.accepts_submission_at(now.into()) {
        Some("This assignment is closed. The hard cutoff deadline has passed.".to_string())
    } else if error.is_some() {
        error
    } else if files.is_empty() {
        Some("Paste your code or attach at least one file before submitting.".to_string())
    } else {
        let files = files
            .iter()
            .map(|file| (file.name.as_str(), &file.data[..]));
        grading_suite(&ctx, row.assignment.id)
            .await?
            .filter(|suite| !suite.accepts(files))
            .map(|suite| suite.requirements())
    };
    if let Some(error) = error {
        let outcome = Outcome {
            submitted: false,
            error: &error,
            code: &code,
        };
        return invalid(assignment_page(&ctx, &v, &user, &class, &row, outcome).await);
    }
    files::store(&ctx, row.assignment.id, user.id, files, true).await?;
    format::redirect(&format!("/ui/students/assignments/{pid}?submitted=1"))
}

pub fn routes() -> Routes {
    Routes::new()
        .prefix("/ui/students")
        .add("/classes", get(my_classes))
        .add("/assignments", get(my_assignments))
        .add("/assignments/{pid}", get(assignment))
        .add("/assignments/{pid}/submit", post(submit))
}
