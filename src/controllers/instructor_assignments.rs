//! Assignments and student extensions, for the people who teach the class.
use std::collections::HashMap;

use chrono::NaiveDateTime;
use loco_rs::prelude::*;
use serde::{Deserialize, Serialize};

use super::{
    files::{self, Upload},
    guards::{Staff, Teacher, managed_assignment, managed_class},
    trimmed,
};
use crate::{
    github::Github,
    models::{
        AssignmentDeadlineType, ClassMembershipRole,
        assignment_attachments::Model as Attachment,
        assignment_repository_setups::{Model as Setup, RepositorySetup, SetupForm},
        assignment_student_extensions::Model as Extension,
        assignments::{self, AssignmentParams},
        class_memberships::Model as Membership,
        classes,
        github_credentials::Model as Credential,
        grading_jobs::Model as GradingJob,
        users,
    },
    views::{
        assignments::{
            AssignmentView, ExtensionView, FileView, GradingResultView, SetupView, SubmissionView,
            display_time, input_time,
        },
        layout::{invalid, page},
    },
};

#[derive(Debug, Deserialize, Serialize)]
struct AssignmentForm {
    title: String,
    #[serde(default)]
    description: String,
    /// Text rather than a number, so a typo gets a message and not a bare 422.
    points: String,
    #[serde(default)]
    due_at: String,
    deadline_type: String,
}

impl Default for AssignmentForm {
    fn default() -> Self {
        Self {
            title: String::new(),
            description: String::new(),
            points: "0".to_string(),
            due_at: String::new(),
            deadline_type: AssignmentDeadlineType::HardCutoff.as_str().to_string(),
        }
    }
}

impl From<&assignments::Model> for AssignmentForm {
    fn from(assignment: &assignments::Model) -> Self {
        Self {
            title: assignment.title.clone(),
            description: assignment.description.clone().unwrap_or_default(),
            points: assignment.points.unwrap_or_default().to_string(),
            due_at: assignment.due_at.map_or_else(String::new, input_time),
            deadline_type: assignment.deadline_type.as_str().to_string(),
        }
    }
}

/// Reads a `datetime-local` value as UTC.
fn parse_time(text: &str) -> Option<DateTimeWithTimeZone> {
    NaiveDateTime::parse_from_str(text.trim(), "%Y-%m-%dT%H:%M")
        .ok()
        .map(|time| time.and_utc().into())
}

impl AssignmentForm {
    fn params(&self) -> std::result::Result<AssignmentParams, &'static str> {
        let points = self.points.trim().parse::<i16>().ok();
        let Some(points) = points.filter(|points| *points >= 0) else {
            return Err("Points must be a whole number from 0 to 32767.");
        };
        let due_at = if self.due_at.trim().is_empty() {
            None
        } else {
            Some(parse_time(&self.due_at).ok_or("Enter a valid due date.")?)
        };
        let deadline_type = AssignmentDeadlineType::parse(&self.deadline_type)
            .ok_or("Choose a valid deadline type.")?;
        Ok(AssignmentParams {
            title: self.title.trim().to_string(),
            description: trimmed(&self.description),
            due_at,
            deadline_type,
            points: Some(points),
        })
    }
}

const INVALID_ASSIGNMENT: &str = "Enter a title of 1 to 255 characters.";

#[derive(Debug, Deserialize)]
struct ExtensionForm {
    due_at: String,
}

async fn assignment_rows(ctx: &AppContext, user: &users::Model) -> Result<Vec<AssignmentView>> {
    let classes = classes::Model::list_visible_with_assignments(&ctx.db, user).await?;
    Ok(classes
        .iter()
        .flat_map(|(class, assignments)| {
            assignments
                .iter()
                .map(move |assignment| AssignmentView::new(class, assignment, 0, user))
        })
        .collect())
}

#[debug_handler]
async fn index(
    Staff(user): Staff,
    State(ctx): State<AppContext>,
    ViewEngine(v): ViewEngine<TeraView>,
) -> Result<Response> {
    let data = data!({ "assignments": assignment_rows(&ctx, &user).await? });
    page(&v, &user, "assignments/index.html", "Assignments", data)
}

/// Just the table, which the "Refresh Table" button swaps in.
#[debug_handler]
async fn table(
    Staff(user): Staff,
    State(ctx): State<AppContext>,
    ViewEngine(v): ViewEngine<TeraView>,
) -> Result<Response> {
    let data = data!({ "assignments": assignment_rows(&ctx, &user).await? });
    format::render().view(&v, "assignments/_table.html", data)
}

fn new_page(
    v: &TeraView,
    user: &users::Model,
    class: &classes::Model,
    form: &AssignmentForm,
    error: &str,
) -> Result<Response> {
    let data = data!({
        "editing": false,
        "action": format!("/ui/instructors/classes/{}/assignments/new", class.pid),
        "class": { "pid": class.pid, "title": class.title },
        "form": form,
        "attachments": [],
        "extensions": [],
        "error": error,
    });
    page(v, user, "assignments/form.html", "Create Assignment", data)
}

/// What a refused form on the edit page held, so it can be shown again. The
/// other forms show what is saved.
enum Typed {
    Nothing,
    Details(AssignmentForm),
    Grading(SetupForm),
}

async fn edit_page(
    ctx: &AppContext,
    v: &TeraView,
    user: &users::Model,
    class: &classes::Model,
    assignment: &assignments::Model,
    typed: Typed,
    error: &str,
) -> Result<Response> {
    let setup = Setup::find_for_assignment(&ctx.db, assignment.id).await?;
    let (form, grading) = match typed {
        Typed::Nothing => (None, None),
        Typed::Details(form) => (Some(form), None),
        Typed::Grading(grading) => (None, Some(grading)),
    };
    let form = form.unwrap_or_else(|| assignment.into());
    let grading = match (grading, &setup) {
        (Some(grading), _) => grading,
        (None, Some(setup)) => setup.try_into()?,
        (None, None) => SetupForm::default(),
    };
    let granted: HashMap<_, _> = Extension::list_for_assignment(&ctx.db, assignment.id)
        .await?
        .into_iter()
        .map(|extension| (extension.student_id, extension.due_at))
        .collect();
    let extensions: Vec<_> = Membership::roster(&ctx.db, class.id)
        .await?
        .iter()
        .filter(|(membership, _)| membership.role == ClassMembershipRole::Student)
        .map(|(_, student)| {
            let extension = granted.get(&student.id).copied();
            ExtensionView::new(student, extension, assignment.due_at)
        })
        .collect();
    let attachments: Vec<_> = Attachment::list_handouts(&ctx.db, assignment.id)
        .await?
        .iter()
        .map(|(attachment, file)| FileView::new(attachment, file))
        .collect();
    let url = format!("/ui/instructors/assignments/{}", assignment.pid);
    let data = data!({
        "editing": true,
        "url": url,
        "action": format!("{url}/edit"),
        "class": { "pid": class.pid, "title": class.title, "docker_image": class.docker_image },
        "form": form,
        "grading": grading,
        "saved_setup": setup.as_ref().map(SetupView::new).transpose()?,
        "attachments": attachments,
        "extensions": extensions,
        "error": error,
    });
    page(v, user, "assignments/form.html", "Edit Assignment", data)
}

#[debug_handler]
async fn new(
    Teacher(user): Teacher,
    State(ctx): State<AppContext>,
    ViewEngine(v): ViewEngine<TeraView>,
    Path(class_pid): Path<Uuid>,
) -> Result<Response> {
    let class = managed_class(&ctx, &user, class_pid).await?;
    new_page(&v, &user, &class, &AssignmentForm::default(), "")
}

#[debug_handler]
async fn create(
    Teacher(user): Teacher,
    State(ctx): State<AppContext>,
    ViewEngine(v): ViewEngine<TeraView>,
    Path(class_pid): Path<Uuid>,
    Form(form): Form<AssignmentForm>,
) -> Result<Response> {
    let class = managed_class(&ctx, &user, class_pid).await?;
    let params = match form.params() {
        Ok(params) => params,
        Err(message) => return invalid(new_page(&v, &user, &class, &form, message)),
    };
    match assignments::Model::create(&ctx.db, class.id, &params, user.id).await {
        Ok(assignment) => format::redirect(&format!(
            "/ui/instructors/assignments/{}/edit",
            assignment.pid
        )),
        Err(ModelError::Validation(_)) => {
            invalid(new_page(&v, &user, &class, &form, INVALID_ASSIGNMENT))
        }
        Err(err) => Err(err.into()),
    }
}

#[debug_handler]
async fn edit(
    Teacher(user): Teacher,
    State(ctx): State<AppContext>,
    ViewEngine(v): ViewEngine<TeraView>,
    Path(pid): Path<Uuid>,
) -> Result<Response> {
    let (class, assignment) = managed_assignment(&ctx, &user, pid).await?;
    edit_page(&ctx, &v, &user, &class, &assignment, Typed::Nothing, "").await
}

#[debug_handler]
async fn update(
    Teacher(user): Teacher,
    State(ctx): State<AppContext>,
    ViewEngine(v): ViewEngine<TeraView>,
    Path(pid): Path<Uuid>,
    Form(form): Form<AssignmentForm>,
) -> Result<Response> {
    let (class, assignment) = managed_assignment(&ctx, &user, pid).await?;
    let message = match form.params() {
        Ok(params) => {
            let item = assignment.clone().into_active_model();
            match item.update_details(&ctx.db, &params, user.id).await {
                Ok(_) => {
                    return format::redirect(&format!("/ui/instructors/classes/{}", class.pid));
                }
                Err(ModelError::Validation(_)) => INVALID_ASSIGNMENT,
                Err(err) => return Err(err.into()),
            }
        }
        Err(message) => message,
    };
    let typed = Typed::Details(form);
    invalid(edit_page(&ctx, &v, &user, &class, &assignment, typed, message).await)
}

/// A student of this class; anyone else is reported as missing.
async fn find_student(
    ctx: &AppContext,
    class: &classes::Model,
    student_pid: Uuid,
) -> Result<users::Model> {
    let student = users::Model::find_by_pid(&ctx.db, &student_pid.to_string()).await?;
    let membership = Membership::find_for(&ctx.db, class.id, student.id).await?;
    if membership.is_some_and(|membership| membership.role == ClassMembershipRole::Student) {
        Ok(student)
    } else {
        Err(Error::NotFound)
    }
}

/// Hands out files with the assignment: everyone in the class can read them.
#[debug_handler]
async fn attach(
    Teacher(user): Teacher,
    State(ctx): State<AppContext>,
    ViewEngine(v): ViewEngine<TeraView>,
    Path(pid): Path<Uuid>,
    multipart: Multipart,
) -> Result<Response> {
    let (class, assignment) = managed_assignment(&ctx, &user, pid).await?;
    let Upload { files, error, .. } = files::read_upload(&ctx, multipart).await?;
    let error = error.or_else(|| {
        files
            .is_empty()
            .then(|| "Choose at least one file.".to_string())
    });
    if let Some(error) = error {
        let typed = Typed::Nothing;
        return invalid(edit_page(&ctx, &v, &user, &class, &assignment, typed, &error).await);
    }
    files::store(&ctx, assignment.id, user.id, files, false).await?;
    format::redirect(&format!(
        "/ui/instructors/assignments/{pid}/edit#attachments"
    ))
}

#[debug_handler]
async fn remove_attachment(
    Teacher(user): Teacher,
    State(ctx): State<AppContext>,
    Path((pid, file_pid)): Path<(Uuid, Uuid)>,
) -> Result<Response> {
    let (_, assignment) = managed_assignment(&ctx, &user, pid).await?;
    let file = Attachment::remove_handout(&ctx.db, assignment.id, file_pid).await?;
    files::discard(&ctx, &file.storage_path).await;
    format::redirect(&format!(
        "/ui/instructors/assignments/{pid}/edit#attachments"
    ))
}

/// Saves where the tests are, once GitHub confirms that all of it exists.
#[debug_handler]
async fn set_up_grading(
    Teacher(user): Teacher,
    State(ctx): State<AppContext>,
    ViewEngine(v): ViewEngine<TeraView>,
    Path(pid): Path<Uuid>,
    Form(form): Form<SetupForm>,
) -> Result<Response> {
    let (class, assignment) = managed_assignment(&ctx, &user, pid).await?;
    match verify_setup(&ctx, &user, &class, &form).await {
        Ok(setup) => {
            Setup::save_verified(&ctx.db, assignment.id, &setup).await?;
            format::redirect(&format!("/ui/instructors/assignments/{pid}/edit#grading"))
        }
        Err(Error::BadRequest(message)) => {
            let typed = Typed::Grading(form);
            invalid(edit_page(&ctx, &v, &user, &class, &assignment, typed, &message).await)
        }
        Err(err) => Err(err),
    }
}

async fn verify_setup(
    ctx: &AppContext,
    user: &users::Model,
    class: &classes::Model,
    form: &SetupForm,
) -> Result<RepositorySetup> {
    let setup = form.parse()?;
    let github = Github::from_context(ctx)?;
    let token = Credential::token_for(&ctx.db, github.cipher(), user).await?;
    let token = token.as_ref().map(|token| token.as_str());
    github.verify(class.pid, &setup, token).await?;
    Ok(setup)
}

/// Everything one student has submitted for the assignment.
#[debug_handler]
async fn submissions(
    Teacher(user): Teacher,
    State(ctx): State<AppContext>,
    ViewEngine(v): ViewEngine<TeraView>,
    Path((pid, student_pid)): Path<(Uuid, Uuid)>,
) -> Result<Response> {
    let (class, assignment) = managed_assignment(&ctx, &user, pid).await?;
    let student = find_student(&ctx, &class, student_pid).await?;
    let row = assignment.for_student(&ctx.db, student.id).await?;
    let submissions: Vec<_> = Attachment::list_submitted(&ctx.db, row.assignment.id, student.id)
        .await?
        .iter()
        .map(|(attachment, file)| SubmissionView::new(&row, attachment, file))
        .collect();
    let grading_results: Vec<_> =
        GradingJob::list_for_student(&ctx.db, row.assignment.id, student.id)
            .await?
            .iter()
            .map(|(job, file_names)| GradingResultView::new(job, file_names))
            .collect();
    let data = data!({
        "assignment": { "pid": pid, "title": row.assignment.title },
        "class": { "title": class.title, "term": class.term },
        "student": { "name": student.display_name(), "email": student.email },
        "class_due_at": row.assignment.due_at.map(display_time),
        "extension_due_at": row.extension_due_at.map(display_time),
        "effective_due_at": row.effective_due_at().map(display_time),
        "submissions": submissions,
        "grading_results": grading_results,
    });
    page(
        &v,
        &user,
        "assignments/submissions.html",
        "Submission History",
        data,
    )
}

#[debug_handler]
async fn grant_extension(
    Teacher(user): Teacher,
    State(ctx): State<AppContext>,
    ViewEngine(v): ViewEngine<TeraView>,
    Path((pid, student_pid)): Path<(Uuid, Uuid)>,
    Form(extension): Form<ExtensionForm>,
) -> Result<Response> {
    let (class, assignment) = managed_assignment(&ctx, &user, pid).await?;
    let student = find_student(&ctx, &class, student_pid).await?;
    let Some(due_at) = parse_time(&extension.due_at) else {
        let typed = Typed::Nothing;
        let message = "Enter a valid extension date.";
        return invalid(edit_page(&ctx, &v, &user, &class, &assignment, typed, message).await);
    };
    Extension::grant(&ctx.db, assignment.id, student.id, due_at, user.id).await?;
    format::redirect(&format!("/ui/instructors/assignments/{pid}/edit"))
}

#[debug_handler]
async fn revoke_extension(
    Teacher(user): Teacher,
    State(ctx): State<AppContext>,
    Path((pid, student_pid)): Path<(Uuid, Uuid)>,
) -> Result<Response> {
    let (_, assignment) = managed_assignment(&ctx, &user, pid).await?;
    let student = users::Model::find_by_pid(&ctx.db, &student_pid.to_string()).await?;
    Extension::revoke(&ctx.db, assignment.id, student.id).await?;
    format::redirect(&format!("/ui/instructors/assignments/{pid}/edit"))
}

pub fn routes() -> Routes {
    Routes::new()
        .prefix("/ui/instructors")
        .add("/assignments", get(index))
        .add("/fragments/assignments/table", get(table))
        .add("/classes/{pid}/assignments/new", get(new))
        .add("/classes/{pid}/assignments/new", post(create))
        .add("/assignments/{pid}/edit", get(edit))
        .add("/assignments/{pid}/edit", post(update))
        .add("/assignments/{pid}/attachments", post(attach))
        .add(
            "/assignments/{pid}/attachments/{file_pid}/delete",
            post(remove_attachment),
        )
        .add("/assignments/{pid}/grading", post(set_up_grading))
        .add(
            "/assignments/{pid}/students/{student_pid}/submissions",
            get(submissions),
        )
        .add(
            "/assignments/{pid}/students/{student_pid}/extension",
            post(grant_extension),
        )
        .add(
            "/assignments/{pid}/students/{student_pid}/extension/delete",
            post(revoke_extension),
        )
}
