use loco_rs::prelude::*;
use sea_orm::{QueryOrder, sea_query::OnConflict};

pub use super::_entities::assignment_student_extensions::{
    self, ActiveModel, Column, Entity, Model,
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
    /// Gives a student their own due date, replacing any earlier extension.
    ///
    /// # Errors
    /// When there is a DB error.
    pub async fn grant(
        db: &DatabaseConnection,
        assignment_id: i64,
        student_id: i64,
        due_at: DateTimeWithTimeZone,
        actor_id: i64,
    ) -> ModelResult<Self> {
        // `before_save` does not run for a bulk-style insert, so the timestamp
        // is set here for the update half of the upsert.
        Ok(Entity::insert(ActiveModel {
            assignment_id: ActiveValue::Set(assignment_id),
            student_id: ActiveValue::Set(student_id),
            due_at: ActiveValue::Set(due_at),
            created_by: ActiveValue::Set(Some(actor_id)),
            modified_by: ActiveValue::Set(Some(actor_id)),
            updated_at: ActiveValue::Set(chrono::Utc::now().into()),
            ..Default::default()
        })
        .on_conflict(
            OnConflict::columns([Column::AssignmentId, Column::StudentId])
                .update_columns([Column::DueAt, Column::ModifiedBy, Column::UpdatedAt])
                .to_owned(),
        )
        .exec_with_returning(db)
        .await?)
    }

    /// Removes a student's extension. Returns whether there was one.
    ///
    /// # Errors
    /// When there is a DB error.
    pub async fn revoke(
        db: &DatabaseConnection,
        assignment_id: i64,
        student_id: i64,
    ) -> ModelResult<bool> {
        let result = Entity::delete_many()
            .filter(Column::AssignmentId.eq(assignment_id))
            .filter(Column::StudentId.eq(student_id))
            .exec(db)
            .await?;
        Ok(result.rows_affected > 0)
    }

    /// Every extension on an assignment, latest due first.
    ///
    /// # Errors
    /// When there is a DB query error.
    pub async fn list_for_assignment(
        db: &DatabaseConnection,
        assignment_id: i64,
    ) -> ModelResult<Vec<Self>> {
        Ok(Entity::find()
            .filter(Column::AssignmentId.eq(assignment_id))
            .order_by_desc(Column::DueAt)
            .order_by_asc(Column::StudentId)
            .all(db)
            .await?)
    }
}
