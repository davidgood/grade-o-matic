use std::collections::HashMap;

use loco_rs::prelude::*;
use sea_orm::{QueryOrder, QuerySelect, Select};

pub use super::_entities::assignment_attachments::{self, ActiveModel, Column, Entity, Model};
use super::{
    grading_jobs,
    uploaded_files::{self, NewFile},
};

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
    /// Records stored files and adds them to an assignment, all or none. For a
    /// submission that is graded automatically, also returns the job to start.
    ///
    /// # Errors
    /// When there is a DB error.
    pub async fn add_files(
        db: &DatabaseConnection,
        assignment_id: i64,
        files: &[NewFile],
        user_id: i64,
        is_submission: bool,
    ) -> ModelResult<Option<grading_jobs::Model>> {
        // One transaction also gives the files of one submission the same time.
        let txn = db.begin().await?;
        let mut file_ids = Vec::with_capacity(files.len());
        for file in files {
            let file = uploaded_files::ActiveModel {
                user_id: ActiveValue::Set(user_id),
                original_name: ActiveValue::Set(file.original_name.clone()),
                storage_path: ActiveValue::Set(file.storage_path.clone()),
                content_type: ActiveValue::Set(file.content_type.clone()),
                file_size: ActiveValue::Set(file.file_size),
                ..Default::default()
            }
            .insert(&txn)
            .await?;
            ActiveModel {
                assignment_id: ActiveValue::Set(assignment_id),
                file_id: ActiveValue::Set(file.id),
                created_by: ActiveValue::Set(Some(user_id)),
                is_submission: ActiveValue::Set(is_submission),
                ..Default::default()
            }
            .insert(&txn)
            .await?;
            file_ids.push(file.id);
        }
        let job = if is_submission {
            grading_jobs::Model::create_for(&txn, assignment_id, user_id, &file_ids, false).await?
        } else {
            None
        };
        txn.commit().await?;
        Ok(job)
    }

    /// Deletes a file the instructor handed out, returning its record so the
    /// caller can delete what was stored. Never touches a submission.
    ///
    /// # Errors
    /// `EntityNotFound` when the assignment has no such file, or a DB error.
    pub async fn remove_handout(
        db: &DatabaseConnection,
        assignment_id: i64,
        file_pid: Uuid,
    ) -> ModelResult<uploaded_files::Model> {
        let file = uploaded_files::Model::find_by_pid(db, file_pid).await?;
        Entity::find()
            .filter(Column::AssignmentId.eq(assignment_id))
            .filter(Column::FileId.eq(file.id))
            .filter(Column::IsSubmission.eq(false))
            .one(db)
            .await?
            .ok_or_else(|| ModelError::EntityNotFound)?;
        file.clone().delete(db).await?;
        Ok(file)
    }

    /// The files the instructor handed out with an assignment, newest first.
    ///
    /// # Errors
    /// When there is a DB query error.
    pub async fn list_handouts(
        db: &DatabaseConnection,
        assignment_id: i64,
    ) -> ModelResult<Vec<(Self, uploaded_files::Model)>> {
        let query = Entity::find().filter(Column::IsSubmission.eq(false));
        Self::list_with_files(db, query, assignment_id).await
    }

    /// What one student submitted for an assignment, newest first.
    ///
    /// # Errors
    /// When there is a DB query error.
    pub async fn list_submitted(
        db: &DatabaseConnection,
        assignment_id: i64,
        student_id: i64,
    ) -> ModelResult<Vec<(Self, uploaded_files::Model)>> {
        let query = Entity::find()
            .filter(Column::IsSubmission.eq(true))
            .filter(Column::CreatedBy.eq(student_id));
        Self::list_with_files(db, query, assignment_id).await
    }

    async fn list_with_files(
        db: &DatabaseConnection,
        query: Select<Entity>,
        assignment_id: i64,
    ) -> ModelResult<Vec<(Self, uploaded_files::Model)>> {
        Ok(query
            .filter(Column::AssignmentId.eq(assignment_id))
            .find_also_related(uploaded_files::Entity)
            .order_by_desc(Column::CreatedAt)
            .order_by_asc(uploaded_files::Column::OriginalName)
            .all(db)
            .await?
            .into_iter()
            .filter_map(|(attachment, file)| file.map(|file| (attachment, file)))
            .collect())
    }

    /// How many files were handed out with each assignment. Assignments without
    /// any are absent.
    ///
    /// # Errors
    /// When there is a DB query error.
    pub async fn count_handouts(
        db: &DatabaseConnection,
        assignment_ids: impl IntoIterator<Item = i64> + Send,
    ) -> ModelResult<HashMap<i64, i64>> {
        let ids: Vec<i64> = assignment_ids.into_iter().collect();
        Ok(Entity::find()
            .select_only()
            .column(Column::AssignmentId)
            .column_as(Column::Id.count(), "attachment_count")
            .filter(Column::AssignmentId.is_in(ids))
            .filter(Column::IsSubmission.eq(false))
            .group_by(Column::AssignmentId)
            .into_tuple::<(i64, i64)>()
            .all(db)
            .await?
            .into_iter()
            .collect())
    }
}
