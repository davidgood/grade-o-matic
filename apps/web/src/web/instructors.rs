use axum::response::Html;
use axum::{
    Extension,
    extract::{Form, FromRef, Multipart, Path, State},
    http::StatusCode,
    response::{IntoResponse, Redirect, Response},
};
use axum_csrf::CsrfToken;
use chrono::{DateTime, NaiveDateTime, Utc};
use minijinja::{context, value::Serde};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use uuid::Uuid;

use crate::common::error::AppError;
use crate::common::jwt::Claims;
use crate::common::multipart_helper::parse_multipart_to_maps;
use crate::domains::assignments::dto::assignment_dto::{
    CreateAssignmentDto, UpdateAssignmentDto, UpsertStudentAssignmentExtensionDto,
};
use crate::domains::assignments::{AssignmentDeadlineType, AssignmentServiceTrait};
use crate::domains::class_memberships::{
    ClassMembershipRole, ClassMembershipServiceTrait,
    dto::class_membership_dto::CreateClassMembershipDto,
};
use crate::domains::classes::ClassServiceTrait;
use crate::domains::classes::dto::class_dto::{ClassDto, CreateClassDto, UpdateClassDto};
use crate::domains::file::{FileServiceTrait, dto::file_dto::UploadFileDto};
use crate::domains::user::{UserAssetPattern, UserRole, UserServiceTrait};

use super::render_template;

#[derive(Clone)]
pub struct InstructorAttachmentDeps {
    assignment_service: Arc<dyn AssignmentServiceTrait>,
    class_service: Arc<dyn ClassServiceTrait>,
    file_service: Arc<dyn FileServiceTrait>,
    asset_pattern: UserAssetPattern,
}

impl<S> FromRef<S> for InstructorAttachmentDeps
where
    Arc<dyn AssignmentServiceTrait>: FromRef<S>,
    Arc<dyn ClassServiceTrait>: FromRef<S>,
    Arc<dyn FileServiceTrait>: FromRef<S>,
    UserAssetPattern: FromRef<S>,
{
    fn from_ref(input: &S) -> Self {
        Self {
            assignment_service: Arc::<dyn AssignmentServiceTrait>::from_ref(input),
            class_service: Arc::<dyn ClassServiceTrait>::from_ref(input),
            file_service: Arc::<dyn FileServiceTrait>::from_ref(input),
            asset_pattern: UserAssetPattern::from_ref(input),
        }
    }
}

#[derive(Clone)]
pub struct InstructorAssignmentEditDeps {
    assignment_service: Arc<dyn AssignmentServiceTrait>,
    class_service: Arc<dyn ClassServiceTrait>,
    class_membership_service: Arc<dyn ClassMembershipServiceTrait>,
    user_service: Arc<dyn UserServiceTrait>,
}

impl<S> FromRef<S> for InstructorAssignmentEditDeps
where
    Arc<dyn AssignmentServiceTrait>: FromRef<S>,
    Arc<dyn ClassServiceTrait>: FromRef<S>,
    Arc<dyn ClassMembershipServiceTrait>: FromRef<S>,
    Arc<dyn UserServiceTrait>: FromRef<S>,
{
    fn from_ref(input: &S) -> Self {
        Self {
            assignment_service: Arc::<dyn AssignmentServiceTrait>::from_ref(input),
            class_service: Arc::<dyn ClassServiceTrait>::from_ref(input),
            class_membership_service: Arc::<dyn ClassMembershipServiceTrait>::from_ref(input),
            user_service: Arc::<dyn UserServiceTrait>::from_ref(input),
        }
    }
}

#[derive(Debug, serde::Serialize)]
struct InstructorStudentSubmissionRow {
    file_id: Uuid,
    origin_file_name: String,
    content_type: String,
    file_size: i64,
    submitted_at: DateTime<Utc>,
    is_late: bool,
    grading_status: String,
    grading_completed_at: Option<DateTime<Utc>>,
}

#[derive(Clone, Debug, serde::Serialize)]
struct InstructorStudentExtensionRow {
    user_id: Uuid,
    username: String,
    email: Option<String>,
    extension_due_at: Option<DateTime<Utc>>,
    effective_due_at: Option<DateTime<Utc>>,
}

fn parse_deadline_type(value: &str) -> Result<AssignmentDeadlineType, AppError> {
    match value {
        "hard_cutoff" => Ok(AssignmentDeadlineType::HardCutoff),
        "soft_deadline" => Ok(AssignmentDeadlineType::SoftDeadline),
        _ => Err(AppError::ValidationError("Invalid deadline type".into())),
    }
}

async fn build_assignment_extension_rows(
    assignment_service: &Arc<dyn AssignmentServiceTrait>,
    class_membership_service: &Arc<dyn ClassMembershipServiceTrait>,
    user_service: &Arc<dyn UserServiceTrait>,
    class_id: Uuid,
    assignment_id: Uuid,
    default_due_at: Option<DateTime<Utc>>,
) -> Result<Vec<InstructorStudentExtensionRow>, AppError> {
    let memberships = class_membership_service.list_by_class_id(class_id).await?;
    let users = user_service.get_users().await?;
    let user_by_id: HashMap<Uuid, _> = users.iter().map(|user| (user.id, user)).collect();
    let extensions = assignment_service
        .list_student_extensions(assignment_id)
        .await?;
    let extension_by_student = extensions
        .into_iter()
        .map(|extension| (extension.student_id, extension))
        .collect::<HashMap<_, _>>();

    Ok(memberships
        .iter()
        .filter(|membership| matches!(membership.role, ClassMembershipRole::Student))
        .filter_map(|membership| {
            user_by_id.get(&membership.user_id).map(|user| {
                let extension_due_at = extension_by_student
                    .get(&membership.user_id)
                    .map(|extension| extension.due_at);
                InstructorStudentExtensionRow {
                    user_id: user.id,
                    username: user.username.clone(),
                    email: user.email.clone(),
                    extension_due_at,
                    effective_due_at: extension_due_at.or(default_due_at),
                }
            })
        })
        .collect())
}

pub async fn instructors_page(
    State(class_service): State<Arc<dyn ClassServiceTrait>>,
    Extension(claims): Extension<Claims>,
) -> Result<Html<String>, AppError> {
    let classes = class_service.list().await?;
    let owned_classes = classes
        .into_iter()
        .filter(|class| class.owner_id == Some(claims.sub))
        .collect::<Vec<_>>();

    let html = render_template(
        "classes/index.html",
        context! {
            title => "Instructors",
            is_instructor => matches!(claims.user_role, UserRole::Instructor),
            classes => Serde(owned_classes),
        },
    )?;
    Ok(Html(html))
}

async fn managed_class(
    service: &dyn ClassServiceTrait,
    class_id: Uuid,
    claims: &Claims,
) -> Result<ClassDto, AppError> {
    if !matches!(claims.user_role, UserRole::Instructor | UserRole::Admin) {
        return Err(AppError::Forbidden);
    }
    let class = service
        .find_by_id(class_id)
        .await?
        .ok_or_else(|| AppError::NotFound("Class not found".into()))?;
    if !matches!(claims.user_role, UserRole::Admin) && class.owner_id != Some(claims.sub) {
        return Err(AppError::Forbidden);
    }
    Ok(class)
}

pub async fn instructor_class_detail_page(
    Path(class_id): Path<Uuid>,
    State(class_service): State<Arc<dyn ClassServiceTrait>>,
    State(assignment_service): State<Arc<dyn AssignmentServiceTrait>>,
    State(class_membership_service): State<Arc<dyn ClassMembershipServiceTrait>>,
    State(user_service): State<Arc<dyn UserServiceTrait>>,
    Extension(claims): Extension<Claims>,
    token: CsrfToken,
) -> Result<Response, AppError> {
    let class = class_service
        .find_by_id(class_id)
        .await?
        .ok_or_else(|| AppError::NotFound("Class not found".into()))?;

    // Allow owner instructors and admins to access class details.
    if !matches!(claims.user_role, UserRole::Admin) && class.owner_id != Some(claims.sub) {
        return Err(AppError::Forbidden);
    }

    let assignments = assignment_service
        .list_by_class_with_attachment_count(class_id)
        .await?;

    let memberships = class_membership_service.list_by_class_id(class_id).await?;
    let users = user_service.get_users().await?;
    let user_by_id: HashMap<Uuid, _> = users.iter().map(|u| (u.id, u)).collect();

    let roster_members = memberships
        .iter()
        .filter_map(|membership| {
            user_by_id.get(&membership.user_id).map(|user| {
                context! {
                    membership_id => Serde(membership.id),
                    user_id => Serde(user.id),
                    username => user.username.clone(),
                    email => user.email.clone(),
                    role => format!("{:?}", membership.role).to_lowercase(),
                }
            })
        })
        .collect::<Vec<_>>();

    let enrolled_user_ids: HashSet<Uuid> = memberships.iter().map(|m| m.user_id).collect();
    let available_students = users
        .into_iter()
        .filter(|user| matches!(user.user_role, UserRole::Student))
        .filter(|user| !enrolled_user_ids.contains(&user.id))
        .map(|user| {
            context! {
                id => Serde(user.id),
                username => user.username,
                email => user.email,
            }
        })
        .collect::<Vec<_>>();

    let html = render_template(
        "classes/class_detail.html",
        context! {
            title => class.title.clone(),
            class => Serde(class),
            assignments => Serde(assignments),
            can_create_assignment => matches!(claims.user_role, UserRole::Instructor | UserRole::Admin),
            roster_members => roster_members,
            available_students => available_students,
            authenticity_token => token.authenticity_token().unwrap_or_default(),
        },
    )?;
    Ok((token, Html(html)).into_response())
}

pub async fn create_class_page(
    Extension(claims): Extension<Claims>,
    token: CsrfToken,
) -> Result<Response, AppError> {
    if !matches!(claims.user_role, UserRole::Instructor | UserRole::Admin) {
        return Err(AppError::Forbidden);
    }

    let authenticity_token = token
        .authenticity_token()
        .map_err(|_| AppError::InternalError)?;

    let html = render_template(
        "classes/create_class.html",
        context! {
            title => "Create Class",
            error => "",
            class => Serde(None::<ClassDto>),
            form_action => "/ui/instructors/classes/new",
            title_value => "",
            term_value => "",
            description_value => "",
            authenticity_token => authenticity_token,
        },
    )?;
    Ok((token, Html(html)).into_response())
}

#[derive(serde::Deserialize)]
pub struct AddRosterStudentForm {
    student_user_id: Uuid,
    authenticity_token: String,
}

#[derive(serde::Deserialize)]
pub struct RemoveRosterStudentForm {
    authenticity_token: String,
}

pub async fn add_student_to_roster(
    Path(class_id): Path<Uuid>,
    State(class_service): State<Arc<dyn ClassServiceTrait>>,
    State(class_membership_service): State<Arc<dyn ClassMembershipServiceTrait>>,
    State(user_service): State<Arc<dyn UserServiceTrait>>,
    Extension(claims): Extension<Claims>,
    token: CsrfToken,
    Form(form): Form<AddRosterStudentForm>,
) -> Result<Response, AppError> {
    if !matches!(claims.user_role, UserRole::Instructor | UserRole::Admin) {
        return Err(AppError::Forbidden);
    }

    if token.verify(&form.authenticity_token).is_err() {
        return Err(AppError::Forbidden);
    }

    let class = class_service
        .find_by_id(class_id)
        .await?
        .ok_or_else(|| AppError::NotFound("Class not found".into()))?;

    if !matches!(claims.user_role, UserRole::Admin) && class.owner_id != Some(claims.sub) {
        return Err(AppError::Forbidden);
    }

    let student = user_service.get_user_by_id(form.student_user_id).await?;
    if !matches!(student.user_role, UserRole::Student) {
        return Err(AppError::ValidationError(
            "Selected user is not a student.".into(),
        ));
    }

    match class_membership_service
        .create(CreateClassMembershipDto {
            class_id,
            user_id: form.student_user_id,
            role: ClassMembershipRole::Student,
        })
        .await
    {
        Ok(_) => Ok((
            StatusCode::SEE_OTHER,
            Redirect::to(&format!("/ui/instructors/classes/{class_id}")),
        )
            .into_response()),
        Err(AppError::DatabaseError(err))
            if err.to_string().contains("duplicate key value")
                || err.to_string().contains("unique") =>
        {
            Ok((
                StatusCode::SEE_OTHER,
                Redirect::to(&format!("/ui/instructors/classes/{class_id}")),
            )
                .into_response())
        }
        Err(err) => Err(err),
    }
}

pub async fn remove_student_from_roster(
    Path((class_id, membership_id)): Path<(Uuid, Uuid)>,
    State(class_service): State<Arc<dyn ClassServiceTrait>>,
    State(class_membership_service): State<Arc<dyn ClassMembershipServiceTrait>>,
    Extension(claims): Extension<Claims>,
    token: CsrfToken,
    Form(form): Form<RemoveRosterStudentForm>,
) -> Result<Response, AppError> {
    if !matches!(claims.user_role, UserRole::Instructor | UserRole::Admin) {
        return Err(AppError::Forbidden);
    }

    if token.verify(&form.authenticity_token).is_err() {
        return Err(AppError::Forbidden);
    }

    let class = class_service
        .find_by_id(class_id)
        .await?
        .ok_or_else(|| AppError::NotFound("Class not found".into()))?;
    if !matches!(claims.user_role, UserRole::Admin) && class.owner_id != Some(claims.sub) {
        return Err(AppError::Forbidden);
    }

    let membership = class_membership_service
        .find_by_id(membership_id)
        .await?
        .ok_or_else(|| AppError::NotFound("Roster membership not found".into()))?;

    if membership.class_id != class_id {
        return Err(AppError::Forbidden);
    }

    class_membership_service.delete(membership_id).await?;
    Ok((
        StatusCode::SEE_OTHER,
        Redirect::to(&format!("/ui/instructors/classes/{class_id}")),
    )
        .into_response())
}

pub async fn edit_class_page(
    Path(class_id): Path<Uuid>,
    State(assignment_service): State<Arc<dyn AssignmentServiceTrait>>,
    State(class_service): State<Arc<dyn ClassServiceTrait>>,
    Extension(claims): Extension<Claims>,
    token: CsrfToken,
) -> Result<Response, AppError> {
    if !matches!(claims.user_role, UserRole::Instructor | UserRole::Admin) {
        return Err(AppError::Forbidden);
    }

    let class = class_service
        .find_by_id(class_id)
        .await?
        .ok_or_else(|| AppError::NotFound("Class not found".into()))?;

    if !matches!(claims.user_role, UserRole::Admin) && class.owner_id != Some(claims.sub) {
        return Err(AppError::Forbidden);
    }

    let authenticity_token = token
        .authenticity_token()
        .map_err(|_| AppError::InternalError)?;

    let html = render_template(
        "classes/create_class.html",
        context! {
            title => "Edit Class",
            class_docker_image => assignment_service.class_docker_image(class_id).await?,
            error => "",
            class => Serde(&class),
            form_action => format!("/ui/instructors/classes/{class_id}/edit"),
            title_value => "",
            term_value => "",
            description_value => "",
            authenticity_token => authenticity_token,
        },
    )?;
    Ok((token, Html(html)).into_response())
}

#[derive(serde::Deserialize)]
pub struct ClassDockerForm {
    authenticity_token: String,
    image: String,
}

pub async fn save_class_docker_default(
    Path(class_id): Path<Uuid>,
    State(assignment_service): State<Arc<dyn AssignmentServiceTrait>>,
    State(class_service): State<Arc<dyn ClassServiceTrait>>,
    Extension(claims): Extension<Claims>,
    token: CsrfToken,
    Form(form): Form<ClassDockerForm>,
) -> Result<Redirect, AppError> {
    if !matches!(claims.user_role, UserRole::Instructor | UserRole::Admin)
        || token.verify(&form.authenticity_token).is_err()
    {
        return Err(AppError::Forbidden);
    }
    let class = class_service
        .find_by_id(class_id)
        .await?
        .ok_or_else(|| AppError::NotFound("Class not found".into()))?;
    if !matches!(claims.user_role, UserRole::Admin) && class.owner_id != Some(claims.sub) {
        return Err(AppError::Forbidden);
    }
    let image = libgrader::grading::instructor_setup::optional_image(&form.image)?;
    assignment_service
        .save_class_docker_image(class_id, image)
        .await?;
    Ok(Redirect::to(&format!(
        "/ui/instructors/classes/{class_id}/edit#docker-default"
    )))
}

#[derive(serde::Deserialize)]
pub struct CreateClassForm {
    title: String,
    description: Option<String>,
    term: Option<String>,
    authenticity_token: String,
}

pub async fn create_class_submit(
    State(class_service): State<Arc<dyn ClassServiceTrait>>,
    Extension(claims): Extension<Claims>,
    token: CsrfToken,
    Form(form): Form<CreateClassForm>,
) -> Result<Response, AppError> {
    if !matches!(claims.user_role, UserRole::Instructor | UserRole::Admin) {
        return Err(AppError::Forbidden);
    }

    if token.verify(&form.authenticity_token).is_err() {
        return Err(AppError::Forbidden);
    }

    let title = form.title.trim().to_string();
    let term_value = form.term.as_deref().unwrap_or("").trim().to_string();
    let description_value = form.description.as_deref().unwrap_or("").trim().to_string();

    if title.is_empty() {
        let html = render_template(
            "classes/create_class.html",
            context! {
                title => "Create Class",
                error => "Title is required.",
                title_value => "",
                term_value => term_value.clone(),
                description_value => description_value.clone(),
                authenticity_token => token.authenticity_token().unwrap_or_default(),
            },
        )?;
        let mut response = (token, Html(html)).into_response();
        *response.status_mut() = StatusCode::BAD_REQUEST;
        return Ok(response);
    }

    let payload = CreateClassDto {
        title,
        description: if description_value.is_empty() {
            None
        } else {
            Some(description_value.clone())
        },
        term: if term_value.is_empty() {
            None
        } else {
            Some(term_value.clone())
        },
        owner_id: Some(claims.sub),
        modified_by: claims.sub,
    };

    match class_service.create(payload).await {
        Ok(created) => Ok((
            StatusCode::SEE_OTHER,
            Redirect::to(&format!("/ui/instructors/classes/{}", created.id)),
        )
            .into_response()),
        Err(err) => {
            let html = render_template(
                "classes/create_class.html",
                context! {
                    title => "Create Class",
                    error => err.to_string(),
                    title_value => form.title,
                    term_value => term_value,
                    description_value => description_value,
                    authenticity_token => token.authenticity_token().unwrap_or_default(),
                },
            )?;
            let mut response = (token, Html(html)).into_response();
            *response.status_mut() = StatusCode::BAD_REQUEST;
            Ok(response)
        }
    }
}

pub async fn edit_class_submit(
    Path(class_id): Path<Uuid>,
    State(class_service): State<Arc<dyn ClassServiceTrait>>,
    Extension(claims): Extension<Claims>,
    token: CsrfToken,
    Form(form): Form<CreateClassForm>,
) -> Result<Response, AppError> {
    if !matches!(claims.user_role, UserRole::Instructor | UserRole::Admin) {
        return Err(AppError::Forbidden);
    }

    if token.verify(&form.authenticity_token).is_err() {
        return Err(AppError::Forbidden);
    }

    let existing = class_service
        .find_by_id(class_id)
        .await?
        .ok_or_else(|| AppError::NotFound("Class not found".into()))?;

    if !matches!(claims.user_role, UserRole::Admin) && existing.owner_id != Some(claims.sub) {
        return Err(AppError::Forbidden);
    }

    let title = form.title.trim().to_string();
    let term_value = form.term.as_deref().unwrap_or("").trim().to_string();
    let description_value = form.description.as_deref().unwrap_or("").trim().to_string();

    if title.is_empty() {
        let html = render_template(
            "classes/create_class.html",
            context! {
                title => "Edit Class",
                error => "Title is required.",
                class => Serde(&existing),
                form_action => format!("/ui/instructors/classes/{class_id}/edit"),
                title_value => title,
                term_value => term_value,
                description_value => description_value,
                authenticity_token => token.authenticity_token().unwrap_or_default(),
            },
        )?;
        let mut response = (token, Html(html)).into_response();
        *response.status_mut() = StatusCode::BAD_REQUEST;
        return Ok(response);
    }

    let payload = UpdateClassDto {
        id: class_id,
        title,
        description: if description_value.is_empty() {
            None
        } else {
            Some(description_value.clone())
        },
        term: if term_value.is_empty() {
            None
        } else {
            Some(term_value.clone())
        },
        owner_id: existing.owner_id,
        modified_by: claims.sub,
    };

    match class_service.update(payload).await {
        Ok(Some(updated)) => Ok((
            StatusCode::SEE_OTHER,
            Redirect::to(&format!("/ui/instructors/classes/{}", updated.id)),
        )
            .into_response()),
        Ok(None) => Err(AppError::NotFound("Class not found".into())),
        Err(err) => {
            let html = render_template(
                "classes/create_class.html",
                context! {
                    title => "Edit Class",
                    error => err.to_string(),
                    class => Serde(&existing),
                    form_action => format!("/ui/instructors/classes/{class_id}/edit"),
                    title_value => "",
                    term_value => term_value,
                    description_value => description_value,
                    authenticity_token => token.authenticity_token().unwrap_or_default(),
                },
            )?;
            let mut response = (token, Html(html)).into_response();
            *response.status_mut() = StatusCode::BAD_REQUEST;
            Ok(response)
        }
    }
}

fn parse_assignment_due_at(value: &str) -> Result<Option<DateTime<Utc>>, AppError> {
    if value.is_empty() {
        return Ok(None);
    }
    let parsed = NaiveDateTime::parse_from_str(value, "%Y-%m-%dT%H:%M")
        .map_err(|_| AppError::ValidationError("Invalid due date format".into()))?;
    Ok(Some(DateTime::<Utc>::from_naive_utc_and_offset(
        parsed, Utc,
    )))
}

fn render_new_assignment(
    class: &ClassDto,
    token: CsrfToken,
    form: Option<&AssignmentForm>,
    error: &str,
) -> Result<Response, AppError> {
    let html = render_template(
        "assignments/create_assignment.html",
        context! {
            title => "Create Assignment",
            class => Serde(class),
            assignment => Serde(None::<Uuid>),
            form_action => format!("/ui/instructors/classes/{}/assignments/new", class.id),
            title_value => form.map(|f| f.title.as_str()).unwrap_or_default(),
            description_value => form.and_then(|f| f.description.as_deref()).unwrap_or_default(),
            points_value => form.map(|f| f.points).unwrap_or_default(),
            due_at_value => form.and_then(|f| f.due_at.as_deref()).unwrap_or_default(),
            deadline_type_value => form.map(|f| f.deadline_type.as_str()).unwrap_or("hard_cutoff"),
            error => error,
            authenticity_token => token.authenticity_token().map_err(|_| AppError::InternalError)?,
        },
    )?;
    let status = if error.is_empty() {
        StatusCode::OK
    } else {
        StatusCode::BAD_REQUEST
    };
    Ok((status, token, Html(html)).into_response())
}

pub async fn create_assignment_page(
    Path(class_id): Path<Uuid>,
    State(class_service): State<Arc<dyn ClassServiceTrait>>,
    Extension(claims): Extension<Claims>,
    token: CsrfToken,
) -> Result<Response, AppError> {
    let class = managed_class(class_service.as_ref(), class_id, &claims).await?;
    render_new_assignment(&class, token, None, "")
}

pub async fn create_assignment_submit(
    Path(class_id): Path<Uuid>,
    State(class_service): State<Arc<dyn ClassServiceTrait>>,
    State(assignment_service): State<Arc<dyn AssignmentServiceTrait>>,
    Extension(claims): Extension<Claims>,
    token: CsrfToken,
    Form(form): Form<AssignmentForm>,
) -> Result<Response, AppError> {
    token
        .verify(&form.authenticity_token)
        .map_err(|_| AppError::Forbidden)?;
    let class = managed_class(class_service.as_ref(), class_id, &claims).await?;
    let payload = match form.create_payload(class_id, claims.sub) {
        Ok(payload) => payload,
        Err(AppError::ValidationError(message)) => {
            return render_new_assignment(&class, token, Some(&form), &message);
        }
        Err(err) => return Err(err),
    };
    let assignment = assignment_service.create(payload).await?;
    Ok(Redirect::to(&format!(
        "/ui/instructors/assignments/{}/edit",
        assignment.id
    ))
    .into_response())
}

impl AssignmentForm {
    fn create_payload(
        &self,
        class_id: Uuid,
        modified_by: Uuid,
    ) -> Result<CreateAssignmentDto, AppError> {
        let title = self.title.trim();
        if title.is_empty() {
            return Err(AppError::ValidationError("Title is required.".into()));
        }
        if title.chars().count() > 255 {
            return Err(AppError::ValidationError(
                "Title cannot exceed 255 characters.".into(),
            ));
        }
        if self.points < 0 {
            return Err(AppError::ValidationError(
                "Points cannot be negative.".into(),
            ));
        }
        Ok(CreateAssignmentDto {
            class_id,
            title: title.to_owned(),
            description: self
                .description
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned),
            points: Some(self.points),
            due_at: parse_assignment_due_at(self.due_at.as_deref().unwrap_or_default().trim())?,
            deadline_type: parse_deadline_type(self.deadline_type.trim())?,
            modified_by,
        })
    }
}

pub async fn edit_assignment_page(
    Path(assignment_id): Path<Uuid>,
    State(assignment_service): State<Arc<dyn AssignmentServiceTrait>>,
    State(class_service): State<Arc<dyn ClassServiceTrait>>,
    State(class_membership_service): State<Arc<dyn ClassMembershipServiceTrait>>,
    State(user_service): State<Arc<dyn UserServiceTrait>>,

    Extension(claims): Extension<Claims>,
    token: CsrfToken,
) -> Result<Response, AppError> {
    if !matches!(claims.user_role, UserRole::Instructor | UserRole::Admin) {
        return Err(AppError::Forbidden);
    }

    let assignment = assignment_service
        .find_by_id(assignment_id)
        .await?
        .ok_or_else(|| AppError::NotFound("Assignment not found".into()))?;

    let class = managed_class(class_service.as_ref(), assignment.class_id, &claims).await?;

    let roster_members = build_assignment_extension_rows(
        &assignment_service,
        &class_membership_service,
        &user_service,
        class.id,
        assignment_id,
        assignment.due_at,
    )
    .await?;

    let authenticity_token = token
        .authenticity_token()
        .map_err(|_| AppError::InternalError)?;

    let repository_setup = assignment_service.repository_setup(assignment_id).await?;
    let class_docker_image = assignment_service.class_docker_image(class.id).await?;
    let mapping_text = repository_setup.as_ref().map(|setup| setup.mapping_text());

    let html = render_template(
        "assignments/create_assignment.html",
        context! {
            repository_setup => Serde(&repository_setup),
            class_docker_image => class_docker_image,
            mapping_text => mapping_text,
            title => "Edit Assignment",
            is_instructor => matches!(claims.user_role, UserRole::Instructor),
            error => "",
            assignment => Serde(&assignment),
            class => Serde(&class),
            attachments => Serde(assignment_service.list_attachments(assignment_id).await?),
            roster_members => Serde(&roster_members),
            upload_message => "",
            upload_error => "",
            form_action => format!("/ui/instructors/assignments/{assignment_id}/edit"),
            title_value => assignment.title.clone(),
            description_value => assignment.description.clone(),
            due_at_value => Serde(assignment.due_at),
            deadline_type_value => Serde(assignment.deadline_type),
            points_value => assignment.points,
            default_due_at => Serde(assignment.due_at),
            authenticity_token => authenticity_token,
        },
    )?;
    Ok((token, Html(html)).into_response())
}

#[derive(serde::Deserialize)]
pub struct RepositorySetupForm {
    authenticity_token: String,
    github_repository: String,
    commit_sha: String,
    docker_image: String,
    test_target: String,
    file_mappings: String,
}

pub async fn save_assignment_repository_setup(
    Path(assignment_id): Path<Uuid>,
    State(assignment_service): State<Arc<dyn AssignmentServiceTrait>>,
    State(class_service): State<Arc<dyn ClassServiceTrait>>,
    Extension(claims): Extension<Claims>,
    token: CsrfToken,
    Extension(credentials): Extension<super::GithubCredentials>,
    Form(form): Form<RepositorySetupForm>,
) -> Result<Redirect, AppError> {
    if token.verify(&form.authenticity_token).is_err() {
        return Err(AppError::Forbidden);
    }
    let class_id =
        check_grading_access(assignment_id, &claims, &assignment_service, &class_service).await?;
    let mut setup = libgrader::grading::instructor_setup::RepositorySetup::parse(
        &form.github_repository,
        &form.commit_sha,
        &form.docker_image,
        &form.test_target,
        &form.file_mappings,
    )?;
    let personal = credentials.token_for(&claims).await?;
    super::github_verification::verify(class_id, &setup, personal.as_deref().map(String::as_str))
        .await?;
    setup.verified_at = Some(Utc::now());
    assignment_service
        .save_repository_setup(assignment_id, setup)
        .await?;
    Ok(Redirect::to(&format!(
        "/ui/instructors/assignments/{assignment_id}/edit#grading"
    )))
}

async fn check_grading_access(
    assignment_id: Uuid,
    claims: &Claims,
    assignment_service: &Arc<dyn AssignmentServiceTrait>,
    class_service: &Arc<dyn ClassServiceTrait>,
) -> Result<Uuid, AppError> {
    if !matches!(claims.user_role, UserRole::Instructor | UserRole::Admin) {
        return Err(AppError::Forbidden);
    }
    let assignment = assignment_service
        .find_by_id(assignment_id)
        .await?
        .ok_or_else(|| AppError::NotFound("Assignment not found".into()))?;
    let class = class_service
        .find_by_id(assignment.class_id)
        .await?
        .ok_or_else(|| AppError::NotFound("Class not found".into()))?;
    if !matches!(claims.user_role, UserRole::Admin) && class.owner_id != Some(claims.sub) {
        return Err(AppError::Forbidden);
    }

    Ok(class.id)
}

pub async fn instructor_student_submission_history_page(
    Path((assignment_id, student_id)): Path<(Uuid, Uuid)>,
    State(assignment_service): State<Arc<dyn AssignmentServiceTrait>>,
    State(class_service): State<Arc<dyn ClassServiceTrait>>,
    State(class_membership_service): State<Arc<dyn ClassMembershipServiceTrait>>,
    State(user_service): State<Arc<dyn UserServiceTrait>>,
    Extension(claims): Extension<Claims>,
) -> Result<Html<String>, AppError> {
    if !matches!(claims.user_role, UserRole::Instructor | UserRole::Admin) {
        return Err(AppError::Forbidden);
    }

    let assignment = assignment_service
        .find_by_id_for_student(assignment_id, student_id)
        .await?
        .ok_or_else(|| AppError::NotFound("Assignment not found".into()))?;

    let class = class_service
        .find_by_id(assignment.class_id)
        .await?
        .ok_or_else(|| AppError::NotFound("Class not found".into()))?;

    if !matches!(claims.user_role, UserRole::Admin) && class.owner_id != Some(claims.sub) {
        return Err(AppError::Forbidden);
    }

    let memberships = class_membership_service.list_by_class_id(class.id).await?;
    let is_enrolled = memberships.iter().any(|membership| {
        membership.user_id == student_id && matches!(membership.role, ClassMembershipRole::Student)
    });
    if !is_enrolled {
        return Err(AppError::NotFound(
            "Student is not enrolled in this class".into(),
        ));
    }

    let student = user_service.get_user_by_id(student_id).await?;
    if !matches!(student.user_role, UserRole::Student) {
        return Err(AppError::NotFound("Student not found".into()));
    }

    let submissions = assignment_service
        .list_student_submission_history(assignment_id, student_id)
        .await?
        .into_iter()
        .map(|submission| InstructorStudentSubmissionRow {
            file_id: submission.file_id,
            origin_file_name: submission.origin_file_name,
            content_type: submission.content_type,
            file_size: submission.file_size,
            submitted_at: submission.submitted_at,
            is_late: submission.is_late,
            grading_status: submission
                .grading_status
                .unwrap_or_else(|| "not_queued".to_string()),
            grading_completed_at: submission.grading_completed_at,
        })
        .collect::<Vec<_>>();

    let grading_results = assignment_service
        .grading_results(assignment_id, student_id, false)
        .await?;
    let html = render_template(
        "assignments/instructor_submission_history.html",
        context! {
            title => format!("Submission History: {}", assignment.title),
            class => Serde(&class),
            assignment => Serde(&assignment),
            student => Serde(&student),
            grading_results => Serde(&grading_results),
            submissions => Serde(&submissions),
            default_due_at => Serde(assignment.due_at),
            effective_due_at => Serde(assignment.effective_due_at.or(assignment.due_at)),
            extension_due_at => Serde(assignment.extension_due_at),
        },
    )?;
    Ok(Html(html))
}

pub async fn edit_assignment_submit(
    Path(assignment_id): Path<Uuid>,
    State(deps): State<InstructorAssignmentEditDeps>,
    Extension(claims): Extension<Claims>,
    token: CsrfToken,
    Form(form): Form<AssignmentForm>,
) -> Result<Response, AppError> {
    if !matches!(claims.user_role, UserRole::Instructor | UserRole::Admin) {
        return Err(AppError::Forbidden);
    }

    if token.verify(&form.authenticity_token).is_err() {
        return Err(AppError::Forbidden);
    }

    let assignment = deps
        .assignment_service
        .find_by_id(assignment_id)
        .await?
        .ok_or_else(|| AppError::NotFound("Assignment not found".into()))?;

    let existing = deps
        .class_service
        .find_by_id(assignment.class_id)
        .await?
        .ok_or_else(|| AppError::NotFound("Class not found".into()))?;

    if !matches!(claims.user_role, UserRole::Admin) && existing.owner_id != Some(claims.sub) {
        return Err(AppError::Forbidden);
    }

    let attachments = deps
        .assignment_service
        .list_attachments(assignment_id)
        .await?;
    let roster_members = build_assignment_extension_rows(
        &deps.assignment_service,
        &deps.class_membership_service,
        &deps.user_service,
        existing.id,
        assignment_id,
        assignment.due_at,
    )
    .await?;

    let title = form.title.trim().to_string();
    let description_value = form.description.as_deref().unwrap_or("").trim().to_string();
    let points = form.points;
    let due_at_value = form.due_at.as_deref().unwrap_or("").trim().to_string();
    let deadline_type_value = form.deadline_type.trim().to_string();

    if title.is_empty() {
        let html = render_template(
            "assignments/create_assignment.html",
            context! {
                title => "Edit Assignment",
                error => "Title is required.",
                assignment => Serde(&assignment),
                class => Serde(&existing),
                attachments => Serde(&attachments),
                upload_message => "",
                upload_error => "",
                form_action => format!("/ui/instructors/assignments/{assignment_id}/edit"),
                title_value => title,
                description_value => description_value,
                due_at_value => due_at_value,
                deadline_type_value => deadline_type_value,
                points_value => points,
                default_due_at => Serde(assignment.due_at),
                roster_members => Serde(&roster_members),
                authenticity_token => token.authenticity_token().unwrap_or_default(),
            },
        )?;
        let mut response = (token, Html(html)).into_response();
        *response.status_mut() = StatusCode::BAD_REQUEST;
        return Ok(response);
    }

    let payload = UpdateAssignmentDto {
        id: assignment_id,
        class_id: assignment.class_id,
        title,
        description: if description_value.is_empty() {
            None
        } else {
            Some(description_value.clone())
        },
        due_at: parse_assignment_due_at(&due_at_value)?,
        deadline_type: parse_deadline_type(&deadline_type_value)?,
        points: if points.is_negative() {
            Some(0)
        } else {
            Some(points)
        },
        modified_by: claims.sub,
    };

    match deps.assignment_service.update(payload).await {
        Ok(updated) => Ok((
            StatusCode::SEE_OTHER,
            Redirect::to(&format!("/ui/instructors/classes/{}", updated.class_id)),
        )
            .into_response()),
        Err(err) => {
            let html = render_template(
                "assignments/create_assignment.html",
                context! {
                    title => "Edit Assignment",
                    error => err.to_string(),
                    assignment => Serde(&assignment),
                    class => Serde(&existing),
                    attachments => Serde(&attachments),
                    upload_message => "",
                    upload_error => "",
                    form_action => format!("/ui/instructors/assignments/{assignment_id}/edit"),
                    title_value => "",
                    due_at_value => due_at_value,
                    deadline_type_value => deadline_type_value,
                    description_value => description_value,
                    points_value => points,
                    default_due_at => Serde(assignment.due_at),
                    roster_members => Serde(&roster_members),
                    authenticity_token => token.authenticity_token().unwrap_or_default(),
                },
            )?;
            let mut response = (token, Html(html)).into_response();
            *response.status_mut() = StatusCode::BAD_REQUEST;
            Ok(response)
        }
    }
}

pub async fn upsert_student_assignment_extension(
    Path((assignment_id, student_id)): Path<(Uuid, Uuid)>,
    State(assignment_service): State<Arc<dyn AssignmentServiceTrait>>,
    State(class_service): State<Arc<dyn ClassServiceTrait>>,
    State(class_membership_service): State<Arc<dyn ClassMembershipServiceTrait>>,
    Extension(claims): Extension<Claims>,
    token: CsrfToken,
    Form(form): Form<StudentAssignmentExtensionForm>,
) -> Result<Response, AppError> {
    if !matches!(claims.user_role, UserRole::Instructor | UserRole::Admin) {
        return Err(AppError::Forbidden);
    }

    if token.verify(&form.authenticity_token).is_err() {
        return Err(AppError::Forbidden);
    }

    let assignment = assignment_service
        .find_by_id(assignment_id)
        .await?
        .ok_or_else(|| AppError::NotFound("Assignment not found".into()))?;

    let class = class_service
        .find_by_id(assignment.class_id)
        .await?
        .ok_or_else(|| AppError::NotFound("Class not found".into()))?;

    if !matches!(claims.user_role, UserRole::Admin) && class.owner_id != Some(claims.sub) {
        return Err(AppError::Forbidden);
    }

    let is_enrolled = class_membership_service
        .list_by_class_id(class.id)
        .await?
        .iter()
        .any(|membership| {
            membership.user_id == student_id
                && matches!(membership.role, ClassMembershipRole::Student)
        });
    if !is_enrolled {
        return Err(AppError::NotFound(
            "Student is not enrolled in this class".into(),
        ));
    }

    let due_at_value = form.due_at.trim();
    let due_at = NaiveDateTime::parse_from_str(due_at_value, "%Y-%m-%dT%H:%M")
        .map_err(|_| AppError::ValidationError("Invalid extension due date format".into()))?;

    assignment_service
        .upsert_student_extension(UpsertStudentAssignmentExtensionDto {
            assignment_id,
            student_id,
            due_at: DateTime::<Utc>::from_naive_utc_and_offset(due_at, Utc),
            modified_by: claims.sub,
        })
        .await?;

    Ok((
        StatusCode::SEE_OTHER,
        Redirect::to(&format!("/ui/instructors/assignments/{assignment_id}/edit")),
    )
        .into_response())
}

pub async fn delete_student_assignment_extension(
    Path((assignment_id, student_id)): Path<(Uuid, Uuid)>,
    State(assignment_service): State<Arc<dyn AssignmentServiceTrait>>,
    State(class_service): State<Arc<dyn ClassServiceTrait>>,
    Extension(claims): Extension<Claims>,
    token: CsrfToken,
    Form(form): Form<DeleteStudentAssignmentExtensionForm>,
) -> Result<Response, AppError> {
    if !matches!(claims.user_role, UserRole::Instructor | UserRole::Admin) {
        return Err(AppError::Forbidden);
    }

    if token.verify(&form.authenticity_token).is_err() {
        return Err(AppError::Forbidden);
    }

    let assignment = assignment_service
        .find_by_id(assignment_id)
        .await?
        .ok_or_else(|| AppError::NotFound("Assignment not found".into()))?;

    let class = class_service
        .find_by_id(assignment.class_id)
        .await?
        .ok_or_else(|| AppError::NotFound("Class not found".into()))?;

    if !matches!(claims.user_role, UserRole::Admin) && class.owner_id != Some(claims.sub) {
        return Err(AppError::Forbidden);
    }

    assignment_service
        .delete_student_extension(assignment_id, student_id)
        .await?;

    Ok((
        StatusCode::SEE_OTHER,
        Redirect::to(&format!("/ui/instructors/assignments/{assignment_id}/edit")),
    )
        .into_response())
}

pub async fn upload_assignment_attachments(
    Path(assignment_id): Path<Uuid>,
    State(deps): State<InstructorAttachmentDeps>,
    Extension(claims): Extension<Claims>,
    token: CsrfToken,
    multipart: Multipart,
) -> Result<Response, AppError> {
    if !matches!(claims.user_role, UserRole::Instructor | UserRole::Admin) {
        return Err(AppError::Forbidden);
    }

    let assignment = deps
        .assignment_service
        .find_by_id(assignment_id)
        .await?
        .ok_or_else(|| AppError::NotFound("Assignment not found".into()))?;

    let class = deps
        .class_service
        .find_by_id(assignment.class_id)
        .await?
        .ok_or_else(|| AppError::NotFound("Class not found".into()))?;

    if !matches!(claims.user_role, UserRole::Admin) && class.owner_id != Some(claims.sub) {
        return Err(AppError::Forbidden);
    }

    let (mut fields, mut files) = parse_multipart_to_maps(multipart, &deps.asset_pattern.0).await?;
    let csrf_token = fields
        .remove("authenticity_token")
        .ok_or_else(|| AppError::ValidationError("Missing authenticity token".into()))?;

    if token.verify(&csrf_token).is_err() {
        return Err(AppError::Forbidden);
    }

    let attachments = files.remove("attachments").unwrap_or_default();
    if attachments.is_empty() {
        let panel = render_template(
            "assignments/partials/_attachments_panel.html",
            context! {
                assignment => Serde(&assignment),
                attachments => Serde(deps.assignment_service.list_attachments(assignment_id).await?),
                authenticity_token => token.authenticity_token().unwrap_or_default(),
                upload_message => "",
                upload_error => "Please choose at least one file.",
            },
        )?;
        let mut response = (token, Html(panel)).into_response();
        *response.status_mut() = StatusCode::BAD_REQUEST;
        return Ok(response);
    }

    let upload_count = attachments.len();
    for file in attachments {
        let upload = UploadFileDto {
            file,
            user_id: Some(claims.sub),
            modified_by: claims.sub,
        };
        let uploaded = match deps
            .file_service
            .process_assignment_file_upload(&upload)
            .await
        {
            Ok(uploaded) => uploaded,
            Err(err) => {
                let panel = render_template(
                    "assignments/partials/_attachments_panel.html",
                    context! {
                        assignment => Serde(&assignment),
                        attachments => Serde(deps.assignment_service.list_attachments(assignment_id).await?),
                        authenticity_token => token.authenticity_token().unwrap_or_default(),
                        upload_message => "",
                        upload_error => err.to_string(),
                    },
                )?;
                let mut response = (token, Html(panel)).into_response();
                *response.status_mut() = StatusCode::BAD_REQUEST;
                return Ok(response);
            }
        };
        deps.assignment_service
            .attach_file(assignment_id, uploaded.id, claims.sub)
            .await?;
    }

    let panel = render_template(
        "assignments/partials/_attachments_panel.html",
        context! {
            assignment => Serde(&assignment),
            attachments => Serde(deps.assignment_service.list_attachments(assignment_id).await?),
            authenticity_token => token.authenticity_token().unwrap_or_default(),
            upload_message => format!("Uploaded {} file(s).", upload_count),
            upload_error => "",
        },
    )?;
    Ok((token, Html(panel)).into_response())
}

#[derive(serde::Deserialize)]
pub struct AssignmentForm {
    title: String,
    description: Option<String>,
    due_at: Option<String>,
    deadline_type: String,
    authenticity_token: String,
    points: i16,
}

#[derive(serde::Deserialize)]
pub struct StudentAssignmentExtensionForm {
    due_at: String,
    authenticity_token: String,
}

#[derive(serde::Deserialize)]
pub struct DeleteStudentAssignmentExtensionForm {
    authenticity_token: String,
}
