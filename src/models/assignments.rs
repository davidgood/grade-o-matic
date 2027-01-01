use std::collections::HashMap;

use loco_rs::prelude::*;
use sea_orm::{sea_query::NullOrdering, Order, QueryOrder, QuerySelect, QueryTrait};
use serde::{Deserialize, Serialize};

pub use super::_entities::assignments::{self, ActiveModel, Column, Entity, Model};
use super::_entities::{assignment_student_extensions as extensions, class_memberships, classes};
use super::{uploaded_files, AssignmentDeadlineType};

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct AssignmentParams {
    pub title: String,
    pub description: Option<String>,
    pub due_at: Option<DateTimeWithTimeZone>,
    pub deadline_type: AssignmentDeadlineType,
    pub points: Option<i16>,
}

/// An assignment as one student sees it, including their own extension.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StudentAssignment {
    pub assignment: Model,
    pub extension_due_at: Option<DateTimeWithTimeZone>,
}

impl StudentAssignment {
    /// The student's extension when they have one, otherwise the class due date.
    #[must_use]
    pub fn effective_due_at(&self) -> Option<DateTimeWithTimeZone> {
        self.extension_due_at.or(self.assignment.due_at)
    }

    /// Soonest due first and undated last, then newest first.
    fn sort_key(&self) -> impl Ord + use<> {
        let due_at = self.effective_due_at();
        (
            due_at.is_none(),
            due_at,
            std::cmp::Reverse(self.assignment.created_at),
        )
    }

    fn is_past_due(&self, at: DateTimeWithTimeZone) -> bool {
        self.effective_due_at().is_some_and(|due_at| at > due_at)
    }

    /// A hard cutoff refuses work after the due time.
    #[must_use]
    pub fn accepts_submission_at(&self, at: DateTimeWithTimeZone) -> bool {
        self.assignment.deadline_type != AssignmentDeadlineType::HardCutoff || !self.is_past_due(at)
    }

    /// A soft deadline accepts work after the due time and marks it late.
    #[must_use]
    pub fn is_late(&self, submitted_at: DateTimeWithTimeZone) -> bool {
        self.assignment.deadline_type == AssignmentDeadlineType::SoftDeadline
            && self.is_past_due(submitted_at)
    }
}

#[derive(Debug, Validate)]
pub struct Validator {
    #[validate(
        length(max = 255, message = "Title cannot exceed 255 characters"),
        custom(function = "super::not_blank", message = "Title is required")
    )]
    pub title: String,
    #[validate(range(min = 0, message = "Points cannot be negative"))]
    pub points: Option<i16>,
}

impl Validatable for ActiveModel {
    fn validator(&self) -> Box<dyn Validate> {
        Box::new(Validator {
            title: self.title.as_ref().to_owned(),
            points: self.points.try_as_ref().copied().flatten(),
        })
    }
}

#[async_trait::async_trait]
impl ActiveModelBehavior for ActiveModel {
    async fn before_save<C>(self, _db: &C, insert: bool) -> std::result::Result<Self, DbErr>
    where
        C: ConnectionTrait,
    {
        self.validate()?;
        if !insert && self.updated_at.is_unchanged() {
            let mut this = self;
            this.updated_at = ActiveValue::Set(chrono::Utc::now().into());
            Ok(this)
        } else {
            Ok(self)
        }
    }
}

impl Model {
    /// Finds a record by its public id.
    ///
    /// # Errors
    /// `EntityNotFound` when there is none, or a DB query error.
    pub async fn find_by_pid(db: &DatabaseConnection, pid: Uuid) -> ModelResult<Self> {
        Entity::find()
            .filter(Column::Pid.eq(pid))
            .one(db)
            .await?
            .ok_or_else(|| ModelError::EntityNotFound)
    }

    /// A class's assignments, soonest due first and undated last.
    ///
    /// # Errors
    /// When there is a DB query error.
    pub async fn list_for_class(db: &DatabaseConnection, class_id: i64) -> ModelResult<Vec<Self>> {
        Ok(Entity::find()
            .filter(Column::ClassId.eq(class_id))
            .order_by_with_nulls(Column::DueAt, Order::Asc, NullOrdering::Last)
            .order_by_desc(Column::CreatedAt)
            .order_by_desc(Column::Id)
            .all(db)
            .await?)
    }

    /// A class's assignments with one student's extensions applied, ordered by
    /// the due date that applies to that student.
    ///
    /// # Errors
    /// When there is a DB query error.
    pub async fn list_for_student(
        db: &DatabaseConnection,
        class_id: i64,
        student_id: i64,
    ) -> ModelResult<Vec<StudentAssignment>> {
        let assignments = Self::list_for_class(db, class_id).await?;
        let extensions = Self::extensions_of(db, student_id).await?;

        let mut rows: Vec<_> = assignments
            .into_iter()
            .map(|assignment| StudentAssignment {
                extension_due_at: extensions.get(&assignment.id).copied(),
                assignment,
            })
            .collect();
        rows.sort_by_key(StudentAssignment::sort_key);
        Ok(rows)
    }

    /// Every assignment in the classes a student belongs to, each with its
    /// class and the student's extension, soonest due first.
    ///
    /// # Errors
    /// When there is a DB query error.
    pub async fn list_enrolled(
        db: &DatabaseConnection,
        student_id: i64,
    ) -> ModelResult<Vec<(classes::Model, StudentAssignment)>> {
        let joined = class_memberships::Entity::find()
            .select_only()
            .column(class_memberships::Column::ClassId)
            .filter(class_memberships::Column::UserId.eq(student_id))
            .into_query();
        let assignments = Entity::find()
            .filter(Column::ClassId.in_subquery(joined))
            .find_also_related(classes::Entity)
            .all(db)
            .await?;
        let extensions = Self::extensions_of(db, student_id).await?;

        let mut rows: Vec<_> = assignments
            .into_iter()
            .filter_map(|(assignment, class)| {
                let row = StudentAssignment {
                    extension_due_at: extensions.get(&assignment.id).copied(),
                    assignment,
                };
                class.map(|class| (class, row))
            })
            .collect();
        rows.sort_by_key(|(_, row)| row.sort_key());
        Ok(rows)
    }

    /// One student's extensions, by assignment.
    ///
    /// # Errors
    /// When there is a DB query error.
    pub async fn extensions_of(
        db: &DatabaseConnection,
        student_id: i64,
    ) -> ModelResult<HashMap<i64, DateTimeWithTimeZone>> {
        Ok(extensions::Entity::find()
            .filter(extensions::Column::StudentId.eq(student_id))
            .all(db)
            .await?
            .into_iter()
            .map(|extension| (extension.assignment_id, extension.due_at))
            .collect())
    }

    /// This assignment with one student's extension applied.
    ///
    /// # Errors
    /// When there is a DB query error.
    pub async fn for_student(
        self,
        db: &DatabaseConnection,
        student_id: i64,
    ) -> ModelResult<StudentAssignment> {
        let extension = extensions::Entity::find()
            .filter(extensions::Column::AssignmentId.eq(self.id))
            .filter(extensions::Column::StudentId.eq(student_id))
            .one(db)
            .await?;
        Ok(StudentAssignment {
            assignment: self,
            extension_due_at: extension.map(|extension| extension.due_at),
        })
    }

    /// Deletes the assignment and all it holds, returning where its files are
    /// stored so the caller can delete those too.
    ///
    /// # Errors
    /// When there is a DB error.
    pub async fn delete_with_files(self, db: &DatabaseConnection) -> ModelResult<Vec<String>> {
        let txn = db.begin().await?;
        let this = Column::Id.eq(self.id);
        let paths = uploaded_files::Model::delete_for_assignments(&txn, this).await?;
        self.delete(&txn).await?;
        txn.commit().await?;
        Ok(paths)
    }

    /// Creates an assignment in a class, recording who created it.
    ///
    /// # Errors
    /// When the assignment is invalid or there is a DB error.
    pub async fn create(
        db: &DatabaseConnection,
        class_id: i64,
        params: &AssignmentParams,
        actor_id: i64,
    ) -> ModelResult<Self> {
        let item = ActiveModel {
            class_id: ActiveValue::Set(class_id),
            title: ActiveValue::Set(params.title.clone()),
            description: ActiveValue::Set(params.description.clone()),
            due_at: ActiveValue::Set(params.due_at),
            deadline_type: ActiveValue::Set(params.deadline_type),
            points: ActiveValue::Set(params.points),
            created_by: ActiveValue::Set(Some(actor_id)),
            modified_by: ActiveValue::Set(Some(actor_id)),
            ..Default::default()
        };
        // Checked here as well as in `before_save`, whose errors reach callers
        // as a database error (a 500) instead of a validation error (a 400).
        item.validate()?;
        Ok(item.insert(db).await?)
    }
}

impl ActiveModel {
    /// Changes the assignment details, recording who changed them.
    ///
    /// # Errors
    /// When the assignment is invalid or there is a DB error.
    pub async fn update_details(
        mut self,
        db: &DatabaseConnection,
        params: &AssignmentParams,
        actor_id: i64,
    ) -> ModelResult<Model> {
        self.title = ActiveValue::Set(params.title.clone());
        self.description = ActiveValue::Set(params.description.clone());
        self.due_at = ActiveValue::Set(params.due_at);
        self.deadline_type = ActiveValue::Set(params.deadline_type);
        self.points = ActiveValue::Set(params.points);
        self.modified_by = ActiveValue::Set(Some(actor_id));
        self.validate()?;
        Ok(self.update(db).await?)
    }
}
