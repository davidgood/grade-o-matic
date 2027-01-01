//! Classes and rosters, for the people who teach them.
use loco_rs::prelude::*;
use serde::{Deserialize, Serialize};

use super::{
    guards::{forbidden, managed_class, Staff, Teacher},
    trimmed,
};
use crate::{
    models::{
        assignment_attachments, assignments,
        class_memberships::{self, Model as Membership},
        classes::{self, ClassParams},
        parse_docker_image, users, ClassMembershipRole, UserRole,
    },
    views::{
        assignments::AssignmentView,
        classes::{ClassView, MemberView, StudentOption},
        layout::{invalid, page},
    },
};

const CLASSES: &str = "/ui/instructors/classes";

#[derive(Debug, Default, Deserialize, Serialize)]
struct ClassForm {
    title: String,
    #[serde(default)]
    term: String,
    #[serde(default)]
    description: String,
}

impl From<&classes::Model> for ClassForm {
    fn from(class: &classes::Model) -> Self {
        Self {
            title: class.title.clone(),
            term: class.term.clone().unwrap_or_default(),
            description: class.description.clone().unwrap_or_default(),
        }
    }
}

impl From<&ClassForm> for ClassParams {
    fn from(form: &ClassForm) -> Self {
        Self {
            title: form.title.trim().to_string(),
            term: trimmed(&form.term),
            description: trimmed(&form.description),
        }
    }
}

#[derive(Debug, Deserialize)]
struct RosterForm {
    /// Empty when nobody was chosen.
    student: String,
}

#[derive(Debug, Deserialize)]
struct DockerForm {
    image: String,
}

/// The form for a new class, or for `class` when editing one.
fn form_page(
    v: &TeraView,
    user: &users::Model,
    class: Option<&classes::Model>,
    form: &ClassForm,
    error: &str,
) -> Result<Response> {
    let (title, action, back) = class.map_or_else(
        || {
            (
                "Create Class",
                format!("{CLASSES}/new"),
                CLASSES.to_string(),
            )
        },
        |class| {
            let url = format!("{CLASSES}/{}", class.pid);
            ("Edit Class", format!("{url}/edit"), url)
        },
    );
    let data = data!({
        "editing": class.is_some(),
        "action": action,
        "back": back,
        "form": form,
        "docker_image": class.and_then(|class| class.docker_image.as_ref()),
        "error": error,
    });
    page(v, user, "classes/form.html", title, data)
}

const INVALID_CLASS: &str = "Enter a title of 1 to 255 characters.";

#[debug_handler]
async fn home() -> Result<Response> {
    format::redirect(CLASSES)
}

#[debug_handler]
async fn index(
    Staff(user): Staff,
    State(ctx): State<AppContext>,
    ViewEngine(v): ViewEngine<TeraView>,
) -> Result<Response> {
    let classes: Vec<_> = classes::Model::list_visible(&ctx.db, &user)
        .await?
        .iter()
        .map(|class| ClassView::new(class, &user))
        .collect();
    let data = data!({ "classes": classes, "can_create": user.can_teach() });
    page(&v, &user, "classes/index.html", "Classes", data)
}

#[debug_handler]
async fn new(
    Teacher(user): Teacher,
    State(_ctx): State<AppContext>,
    ViewEngine(v): ViewEngine<TeraView>,
) -> Result<Response> {
    form_page(&v, &user, None, &ClassForm::default(), "")
}

#[debug_handler]
async fn create(
    Teacher(user): Teacher,
    State(ctx): State<AppContext>,
    ViewEngine(v): ViewEngine<TeraView>,
    Form(form): Form<ClassForm>,
) -> Result<Response> {
    match classes::Model::create(&ctx.db, &(&form).into(), user.id, user.id).await {
        Ok(class) => format::redirect(&format!("{CLASSES}/{}", class.pid)),
        Err(ModelError::Validation(_)) => invalid(form_page(&v, &user, None, &form, INVALID_CLASS)),
        Err(err) => Err(err.into()),
    }
}

async fn detail_page(
    ctx: &AppContext,
    v: &TeraView,
    user: &users::Model,
    class: &classes::Model,
    error: &str,
) -> Result<Response> {
    let assignments = assignments::Model::list_for_class(&ctx.db, class.id).await?;
    let counts = assignment_attachments::Model::count_handouts(
        &ctx.db,
        assignments.iter().map(|assignment| assignment.id),
    )
    .await?;
    let assignments: Vec<_> = assignments
        .iter()
        .map(|assignment| {
            let count = counts.get(&assignment.id).copied().unwrap_or_default();
            AssignmentView::new(class, assignment, count, user)
        })
        .collect();
    let members: Vec<_> = Membership::roster(&ctx.db, class.id)
        .await?
        .iter()
        .map(|(membership, member)| MemberView::new(membership, member))
        .collect();
    let students: Vec<_> = users::Model::list_students_outside(&ctx.db, class.id)
        .await?
        .iter()
        .map(StudentOption::from)
        .collect();
    let data = data!({
        "class": ClassView::new(class, user),
        "assignments": assignments,
        "members": members,
        "students": students,
        "error": error,
    });
    page(v, user, "classes/detail.html", &class.title, data)
}

#[debug_handler]
async fn show(
    Teacher(user): Teacher,
    State(ctx): State<AppContext>,
    ViewEngine(v): ViewEngine<TeraView>,
    Path(pid): Path<Uuid>,
) -> Result<Response> {
    let class = managed_class(&ctx, &user, pid).await?;
    detail_page(&ctx, &v, &user, &class, "").await
}

#[debug_handler]
async fn edit(
    Teacher(user): Teacher,
    State(ctx): State<AppContext>,
    ViewEngine(v): ViewEngine<TeraView>,
    Path(pid): Path<Uuid>,
) -> Result<Response> {
    let class = managed_class(&ctx, &user, pid).await?;
    form_page(&v, &user, Some(&class), &(&class).into(), "")
}

#[debug_handler]
async fn update(
    Teacher(user): Teacher,
    State(ctx): State<AppContext>,
    ViewEngine(v): ViewEngine<TeraView>,
    Path(pid): Path<Uuid>,
    Form(form): Form<ClassForm>,
) -> Result<Response> {
    let class = managed_class(&ctx, &user, pid).await?;
    let saved = class
        .clone()
        .into_active_model()
        .update_details(&ctx.db, &(&form).into(), user.id)
        .await;
    match saved {
        Ok(class) => format::redirect(&format!("{CLASSES}/{}", class.pid)),
        Err(ModelError::Validation(_)) => {
            invalid(form_page(&v, &user, Some(&class), &form, INVALID_CLASS))
        }
        Err(err) => Err(err.into()),
    }
}

#[debug_handler]
async fn set_docker_default(
    Teacher(user): Teacher,
    State(ctx): State<AppContext>,
    ViewEngine(v): ViewEngine<TeraView>,
    Path(pid): Path<Uuid>,
    Form(form): Form<DockerForm>,
) -> Result<Response> {
    let mut class = managed_class(&ctx, &user, pid).await?;
    match parse_docker_image(&form.image) {
        Ok(image) => {
            let item = class.into_active_model();
            item.set_docker_image(&ctx.db, image, user.id).await?;
            format::redirect(&format!("{CLASSES}/{pid}/edit#docker-default"))
        }
        Err(Error::BadRequest(message)) => {
            // Show what was typed; this copy is never saved.
            class.docker_image = Some(form.image);
            let details = ClassForm::from(&class);
            invalid(form_page(&v, &user, Some(&class), &details, &message))
        }
        Err(err) => Err(err),
    }
}

#[debug_handler]
async fn add_student(
    Teacher(user): Teacher,
    State(ctx): State<AppContext>,
    ViewEngine(v): ViewEngine<TeraView>,
    Path(pid): Path<Uuid>,
    Form(form): Form<RosterForm>,
) -> Result<Response> {
    let class = managed_class(&ctx, &user, pid).await?;
    let student = match Uuid::parse_str(&form.student) {
        Ok(pid) => match users::Model::find_by_pid(&ctx.db, &pid.to_string()).await {
            Ok(student) => Some(student),
            Err(ModelError::EntityNotFound) => None,
            Err(err) => return Err(err.into()),
        },
        Err(_) => None,
    };
    let Some(student) = student.filter(|student| student.role == UserRole::Student) else {
        return invalid(detail_page(&ctx, &v, &user, &class, "Choose a student to add.").await);
    };
    let role = ClassMembershipRole::Student;
    match Membership::enroll(&ctx.db, class.id, student.id, role).await {
        // Adding someone twice, by a double click for example, is harmless.
        Ok(_) | Err(ModelError::EntityAlreadyExists) => {
            format::redirect(&format!("{CLASSES}/{pid}"))
        }
        Err(err) => Err(err.into()),
    }
}

#[debug_handler]
async fn remove_member(
    Teacher(user): Teacher,
    State(ctx): State<AppContext>,
    Path((pid, membership_pid)): Path<(Uuid, Uuid)>,
) -> Result<Response> {
    let class = managed_class(&ctx, &user, pid).await?;
    let membership = class_memberships::Model::find_by_pid(&ctx.db, membership_pid).await?;
    if membership.class_id != class.id {
        return forbidden("that person is on another class's roster");
    }
    membership.delete(&ctx.db).await?;
    format::redirect(&format!("{CLASSES}/{pid}"))
}

pub fn routes() -> Routes {
    Routes::new()
        .prefix("/ui/instructors")
        .add("/", get(home))
        .add("/classes", get(index))
        .add("/classes/new", get(new))
        .add("/classes/new", post(create))
        .add("/classes/{pid}", get(show))
        .add("/classes/{pid}/edit", get(edit))
        .add("/classes/{pid}/edit", post(update))
        .add("/classes/{pid}/docker-default", post(set_docker_default))
        .add("/classes/{pid}/roster", post(add_student))
        .add(
            "/classes/{pid}/roster/{membership_pid}/delete",
            post(remove_member),
        )
}
