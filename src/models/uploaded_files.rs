use loco_rs::prelude::*;
use sea_orm::{sea_query::SimpleExpr, DatabaseTransaction, QuerySelect, QueryTrait};

pub use super::_entities::uploaded_files::{self, ActiveModel, Column, Entity, Model};
use super::{
    assignment_attachments, assignments, class_memberships, classes, grading_job_files,
    grading_jobs, users,
};

/// A file that is already in storage and not yet in the database.
#[derive(Debug, Clone)]
pub struct NewFile {
    pub original_name: String,
    pub storage_path: String,
    pub content_type: String,
    pub file_size: i64,
}

#[async_trait::async_trait]
impl ActiveModelBehavior for ActiveModel {
    async fn before_save<C>(self, _db: &C, insert: bool) -> std::result::Result<Self, DbErr>
    where
        C: ConnectionTrait,
    {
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

    /// Deletes the records of every file handed out, submitted or graded for the
    /// matching assignments. Returns where they are stored.
    ///
    /// # Errors
    /// When there is a DB error.
    pub async fn delete_for_assignments(
        txn: &DatabaseTransaction,
        filter: SimpleExpr,
    ) -> ModelResult<Vec<String>> {
        let assignments = assignments::Entity::find()
            .select_only()
            .column(assignments::Column::Id)
            .filter(filter)
            .into_query();
        let attached = assignment_attachments::Entity::find()
            .select_only()
            .column(assignment_attachments::Column::FileId)
            .filter(assignment_attachments::Column::AssignmentId.in_subquery(assignments.clone()))
            .into_query();
        let graded = grading_job_files::Entity::find()
            .select_only()
            .column(grading_job_files::Column::FileId)
            .inner_join(grading_jobs::Entity)
            .filter(grading_jobs::Column::AssignmentId.in_subquery(assignments))
            .into_query();
        let files = Entity::delete_many()
            .filter(
                Condition::any()
                    .add(Column::Id.in_subquery(attached))
                    .add(Column::Id.in_subquery(graded)),
            )
            .exec_with_returning(txn)
            .await?;
        Ok(files.into_iter().map(|file| file.storage_path).collect())
    }

    /// Whether `user` may download this file: the person who uploaded it,
    /// whoever manages the class it belongs to, and, for a file the instructor
    /// handed out, everyone in that class.
    ///
    /// # Errors
    /// When there is a DB query error.
    pub async fn is_readable_by(
        &self,
        db: &DatabaseConnection,
        user: &users::Model,
    ) -> ModelResult<bool> {
        if self.user_id == user.id {
            return Ok(true);
        }
        let attachments = assignment_attachments::Entity::find()
            .filter(assignment_attachments::Column::FileId.eq(self.id))
            .find_also_related(assignments::Entity)
            .all(db)
            .await?;
        for (attachment, assignment) in attachments {
            let Some(assignment) = assignment else {
                continue;
            };
            let class = classes::Entity::find_by_id(assignment.class_id)
                .one(db)
                .await?;
            if class.is_some_and(|class| class.is_managed_by(user)) {
                return Ok(true);
            }
            if !attachment.is_submission
                && class_memberships::Model::find_for(db, assignment.class_id, user.id)
                    .await?
                    .is_some()
            {
                return Ok(true);
            }
        }
        Ok(false)
    }
}
