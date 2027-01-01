use loco_rs::model::ModelResult;
use sea_orm::prelude::DateTimeWithTimeZone;
use serde::Serialize;
use uuid::Uuid;

use crate::models::{
    assignment_attachments,
    assignment_repository_setups::{self, FileMapping},
    assignments::{self, StudentAssignment},
    classes, grading_jobs, uploaded_files, users, AssignmentDeadlineType, GradingStatus,
};

/// A time as people read it. All times are shown in UTC.
#[must_use]
pub fn display_time(time: DateTimeWithTimeZone) -> String {
    time.to_utc().format("%b %-d, %Y %H:%M UTC").to_string()
}

/// A time as a `datetime-local` input holds it, in UTC.
#[must_use]
pub fn input_time(time: DateTimeWithTimeZone) -> String {
    time.to_utc().format("%Y-%m-%dT%H:%M").to_string()
}

const fn deadline_label(deadline_type: AssignmentDeadlineType) -> &'static str {
    match deadline_type {
        AssignmentDeadlineType::HardCutoff => "Hard cutoff",
        AssignmentDeadlineType::SoftDeadline => "Soft deadline",
    }
}

/// An assignment as staff see it.
#[derive(Debug, Serialize)]
pub struct AssignmentView {
    pub pid: Uuid,
    pub class_title: String,
    pub title: String,
    pub description: Option<String>,
    pub due_at: Option<String>,
    pub deadline: &'static str,
    pub points: Option<i16>,
    pub attachment_count: i64,
    /// Whether the person looking at it may change it.
    pub can_manage: bool,
}

impl AssignmentView {
    #[must_use]
    pub fn new(
        class: &classes::Model,
        assignment: &assignments::Model,
        attachment_count: i64,
        viewer: &users::Model,
    ) -> Self {
        Self {
            pid: assignment.pid,
            class_title: class.title.clone(),
            title: assignment.title.clone(),
            description: assignment.description.clone(),
            due_at: assignment.due_at.map(display_time),
            deadline: deadline_label(assignment.deadline_type),
            points: assignment.points,
            attachment_count,
            can_manage: class.is_managed_by(viewer),
        }
    }
}

/// An assignment as one student sees it.
#[derive(Debug, Serialize)]
pub struct StudentAssignmentView {
    pub pid: Uuid,
    pub class_title: String,
    pub class_term: Option<String>,
    pub title: String,
    pub description: Option<String>,
    /// When it is due for this student, extension included.
    pub due_at: Option<String>,
    pub deadline: &'static str,
    pub has_extension: bool,
    /// The due date for the rest of the class.
    pub class_due_at: Option<String>,
    pub points: Option<i16>,
}

impl StudentAssignmentView {
    #[must_use]
    pub fn new(class: &classes::Model, row: &StudentAssignment) -> Self {
        let assignment = &row.assignment;
        Self {
            pid: assignment.pid,
            class_title: class.title.clone(),
            class_term: class.term.clone(),
            title: assignment.title.clone(),
            description: assignment.description.clone(),
            due_at: row.effective_due_at().map(display_time),
            deadline: deadline_label(assignment.deadline_type),
            has_extension: row.extension_due_at.is_some(),
            class_due_at: assignment.due_at.map(display_time),
            points: assignment.points,
        }
    }
}

/// A student's due date on the assignment edit page.
#[derive(Debug, Serialize)]
pub struct ExtensionView {
    pub student_pid: Uuid,
    pub name: String,
    pub email: String,
    pub effective_due_at: Option<String>,
    /// The extension as an input value, if the student has one.
    pub extension_due_at: Option<String>,
}

impl ExtensionView {
    #[must_use]
    pub fn new(
        student: &users::Model,
        extension: Option<DateTimeWithTimeZone>,
        class_due_at: Option<DateTimeWithTimeZone>,
    ) -> Self {
        Self {
            student_pid: student.pid,
            name: student.display_name().to_string(),
            email: student.email.clone(),
            effective_due_at: extension.or(class_due_at).map(display_time),
            extension_due_at: extension.map(input_time),
        }
    }
}

/// The saved grading setup.
#[derive(Debug, Serialize)]
pub struct SetupView {
    pub github_repository: String,
    pub commit_sha: String,
    /// The assignment's own image, if it has one.
    pub docker_image: Option<String>,
    pub test_target: String,
    pub mappings: Vec<FileMapping>,
    pub verified_at: String,
}

impl SetupView {
    /// # Errors
    /// When the stored mappings cannot be read.
    pub fn new(setup: &assignment_repository_setups::Model) -> ModelResult<Self> {
        Ok(Self {
            github_repository: setup.github_repository.clone(),
            commit_sha: setup.commit_sha.clone(),
            docker_image: setup.docker_image.clone(),
            test_target: setup.test_target.clone(),
            mappings: setup.mappings()?,
            verified_at: display_time(setup.verified_at),
        })
    }
}

/// A stored file, as a link to download it.
#[derive(Debug, Serialize)]
pub struct FileView {
    pub pid: Uuid,
    pub name: String,
    pub content_type: String,
    pub size: i64,
    pub uploaded_at: String,
}

impl FileView {
    #[must_use]
    pub fn new(attachment: &assignment_attachments::Model, file: &uploaded_files::Model) -> Self {
        Self {
            pid: file.pid,
            name: file.original_name.clone(),
            content_type: file.content_type.clone(),
            size: file.file_size,
            uploaded_at: display_time(attachment.created_at),
        }
    }
}

/// A file a student submitted.
#[derive(Debug, Serialize)]
pub struct SubmissionView {
    #[serde(flatten)]
    pub file: FileView,
    pub is_late: bool,
}

impl SubmissionView {
    #[must_use]
    pub fn new(
        row: &StudentAssignment,
        attachment: &assignment_attachments::Model,
        file: &uploaded_files::Model,
    ) -> Self {
        Self {
            file: FileView::new(attachment, file),
            is_late: row.is_late(attachment.created_at),
        }
    }
}

/// How one submission did in automatic grading.
#[derive(Debug, Serialize)]
pub struct GradingResultView {
    pub submitted_at: String,
    pub status: &'static str,
    pub summary: Option<String>,
    pub file_names: String,
}

impl GradingResultView {
    #[must_use]
    pub fn new(job: &grading_jobs::Model, file_names: &[String]) -> Self {
        Self {
            submitted_at: display_time(job.created_at),
            status: match job.status {
                GradingStatus::Queued => "Queued",
                GradingStatus::Running => "Running",
                GradingStatus::Completed => "Completed",
                GradingStatus::Failed => "Grading error",
            },
            summary: job.result_summary.clone(),
            file_names: file_names.join(", "),
        }
    }
}
