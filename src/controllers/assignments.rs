//! The JSON API for assignments.
use std::collections::HashMap;

use axum::http::StatusCode;
use loco_rs::prelude::*;
use sea_orm::QueryOrder;
use serde::Deserialize;

use super::{
    files,
    guards::{managed_assignment, managed_class},
};
use crate::{
    dtos::{
        assignments::{AssignmentDto, CreateAssignment, SaveAssignment},
        common::Page,
    },
    models::{
        AssignmentDeadlineType,
        assignments::{AssignmentParams, Column, Entity, Model, StudentAssignment},
        classes, users,
    },
};

#[derive(Debug, Deserialize)]
struct Filter {
    /// Only this class.
    class_id: Option<Uuid>,
}

fn params(body: &SaveAssignment) -> Result<AssignmentParams> {
    let Some(deadline_type) = AssignmentDeadlineType::parse(&body.deadline_type) else {
        return bad_request("deadline_type must be hard_cutoff or soft_deadline");
    };
    Ok(AssignmentParams {
        title: body.title.trim().to_string(),
        description: body.description.clone(),
        due_at: body.due_at,
        deadline_type,
        points: body.points,
    })
}

const fn without_extension(assignment: Model) -> StudentAssignment {
    StudentAssignment {
        assignment,
        extension_due_at: None,
    }
}

#[debug_handler]
async fn list(
    auth: auth::JWTWithUser<users::Model>,
    State(ctx): State<AppContext>,
    Query(filter): Query<Filter>,
    Query(pagination): Query<query::PaginationQuery>,
) -> Result<Response> {
    let classes: HashMap<_, _> = classes::Model::list_visible(&ctx.db, &auth.user)
        .await?
        .into_iter()
        .filter(|class| filter.class_id.is_none_or(|pid| pid == class.pid))
        .map(|class| (class.id, class.pid))
        .collect();
    let assignments = Entity::find()
        .filter(Column::ClassId.is_in(classes.keys().copied()))
        .order_by_asc(Column::Id);
    let res = query::paginate(&ctx.db, assignments, None, &pagination).await?;
    let extensions = Model::extensions_of(&ctx.db, auth.user.id).await?;
    let items = res
        .page
        .into_iter()
        .filter_map(|assignment| {
            let class_pid = *classes.get(&assignment.class_id)?;
            let row = StudentAssignment {
                extension_due_at: extensions.get(&assignment.id).copied(),
                assignment,
            };
            Some(AssignmentDto::new(class_pid, row))
        })
        .collect();
    format::json(Page::new(&res.meta, items))
}

#[debug_handler]
async fn get_one(
    auth: auth::JWTWithUser<users::Model>,
    State(ctx): State<AppContext>,
    Path(pid): Path<Uuid>,
) -> Result<Response> {
    let assignment = Model::find_by_pid(&ctx.db, pid).await?;
    // Missing, not forbidden, for anyone outside the class.
    let class = classes::Entity::visible_to(&auth.user)
        .filter(classes::Column::Id.eq(assignment.class_id))
        .one(&ctx.db)
        .await?
        .ok_or(Error::NotFound)?;
    let row = assignment.for_student(&ctx.db, auth.user.id).await?;
    format::json(AssignmentDto::new(class.pid, row))
}

#[debug_handler]
async fn create(
    auth: auth::JWTWithUser<users::Model>,
    State(ctx): State<AppContext>,
    Json(body): Json<CreateAssignment>,
) -> Result<Response> {
    let class = managed_class(&ctx, &auth.user, body.class_id).await?;
    let params = params(&body.assignment)?;
    let assignment = Model::create(&ctx.db, class.id, &params, auth.user.id).await?;
    let dto = AssignmentDto::new(class.pid, without_extension(assignment));
    Ok((StatusCode::CREATED, Json(dto)).into_response())
}

#[debug_handler]
async fn update(
    auth: auth::JWTWithUser<users::Model>,
    State(ctx): State<AppContext>,
    Path(pid): Path<Uuid>,
    Json(body): Json<SaveAssignment>,
) -> Result<Response> {
    let (class, assignment) = managed_assignment(&ctx, &auth.user, pid).await?;
    let assignment = assignment
        .into_active_model()
        .update_details(&ctx.db, &params(&body)?, auth.user.id)
        .await?;
    format::json(AssignmentDto::new(class.pid, without_extension(assignment)))
}

/// Deletes the assignment with everything handed out and submitted for it.
#[debug_handler]
async fn remove(
    auth: auth::JWTWithUser<users::Model>,
    State(ctx): State<AppContext>,
    Path(pid): Path<Uuid>,
) -> Result<Response> {
    let (_, assignment) = managed_assignment(&ctx, &auth.user, pid).await?;
    files::discard_all(&ctx, assignment.delete_with_files(&ctx.db).await?).await;
    Ok(StatusCode::NO_CONTENT.into_response())
}

pub fn routes() -> Routes {
    Routes::new()
        .prefix("/api/assignments")
        .add("/", get(list))
        .add("/", post(create))
        .add("/{pid}", get(get_one))
        .add("/{pid}", put(update))
        .add("/{pid}", delete(remove))
}
