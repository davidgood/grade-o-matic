use std::collections::HashMap;

use loco_rs::prelude::*;
use sea_orm::{DatabaseTransaction, ExprTrait, QueryOrder, sea_query::Expr};

pub use super::_entities::grading_jobs::{self, ActiveModel, Column, Entity, Model};
use super::{
    GradingStatus,
    assignment_grading_configs::{Model as Config, PythonSuite},
    grading_job_files, uploaded_files,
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
    /// Records that these files are to be graded, unless the assignment is not
    /// graded automatically. A reference run tries out a suite that is still
    /// switched off.
    ///
    /// The worker has to be told separately: see `workers::grading`.
    ///
    /// # Errors
    /// When there is a DB error.
    pub async fn create_for(
        txn: &DatabaseTransaction,
        assignment_id: i64,
        user_id: i64,
        file_ids: &[i64],
        reference_run: bool,
    ) -> ModelResult<Option<Self>> {
        let config = Config::find_for_assignment(txn, assignment_id).await?;
        let Some(config) = config.filter(|config| config.enabled || reference_run) else {
            return Ok(None);
        };
        let job = ActiveModel {
            assignment_id: ActiveValue::Set(assignment_id),
            submitted_by: ActiveValue::Set(Some(user_id)),
            suite: ActiveValue::Set(config.suite),
            // A reference run uses, and so tries out, the worker's own image.
            runtime_image: ActiveValue::Set(config.runtime_image.filter(|_| !reference_run)),
            reference_run: ActiveValue::Set(reference_run),
            ..Default::default()
        }
        .insert(txn)
        .await?;
        let files = file_ids
            .iter()
            .map(|file_id| grading_job_files::ActiveModel {
                grading_job_id: ActiveValue::Set(job.id),
                file_id: ActiveValue::Set(*file_id),
                ..Default::default()
            });
        grading_job_files::Entity::insert_many(files)
            .exec_without_returning(txn)
            .await?;
        Ok(Some(job))
    }

    /// Takes a job to work on, or `None` if it is already finished. A running
    /// one may be taken again: the queue hands it out twice only after its
    /// worker died. `default_image` serves jobs that do not name their own.
    ///
    /// # Errors
    /// When there is a DB error.
    pub async fn claim(
        db: &DatabaseConnection,
        id: i64,
        default_image: Option<&str>,
    ) -> ModelResult<Option<Self>> {
        let now: DateTimeWithTimeZone = chrono::Utc::now().into();
        let jobs = Entity::update_many()
            .set(ActiveModel {
                status: ActiveValue::Set(GradingStatus::Running),
                updated_at: ActiveValue::Set(now),
                ..Default::default()
            })
            .col_expr(Column::AttemptCount, Expr::col(Column::AttemptCount).add(1))
            .col_expr(Column::StartedAt, Expr::col(Column::StartedAt).if_null(now))
            .col_expr(
                Column::RuntimeImage,
                Expr::col(Column::RuntimeImage).if_null(default_image.map(ToString::to_string)),
            )
            .filter(Column::Id.eq(id))
            .filter(Column::Status.is_in([GradingStatus::Queued, GradingStatus::Running]))
            .exec_with_returning(db)
            .await?;
        Ok(jobs.into_iter().next())
    }

    /// Publishes how many cases passed, or that grading itself failed. Returns
    /// false, changing nothing, if another attempt has taken over since.
    ///
    /// # Errors
    /// When there is a DB error.
    pub async fn finish(
        &self,
        db: &DatabaseConnection,
        passed: Option<usize>,
    ) -> ModelResult<bool> {
        let (status, summary, all_passed) = match passed {
            Some(passed) => {
                let total = self.python_suite()?.cases.len();
                let summary = format!("{passed} of {total} tests passed.");
                (GradingStatus::Completed, summary, Some(passed == total))
            }
            None => (
                GradingStatus::Failed,
                "The grader could not complete this attempt.".to_string(),
                None,
            ),
        };
        let now: DateTimeWithTimeZone = chrono::Utc::now().into();
        let result = Entity::update_many()
            .set(ActiveModel {
                status: ActiveValue::Set(status),
                result_summary: ActiveValue::Set(Some(summary)),
                all_tests_passed: ActiveValue::Set(all_passed),
                completed_at: ActiveValue::Set(Some(now)),
                updated_at: ActiveValue::Set(now),
                ..Default::default()
            })
            .filter(Column::Id.eq(self.id))
            .filter(Column::Status.eq(self.status))
            .filter(Column::AttemptCount.eq(self.attempt_count))
            .exec(db)
            .await?;
        Ok(result.rows_affected > 0)
    }

    /// # Errors
    /// When the stored suite is not in the format this app writes.
    pub fn python_suite(&self) -> ModelResult<PythonSuite> {
        serde_json::from_value(self.suite.clone()).map_err(ModelError::wrap)
    }

    /// The files this job grades.
    ///
    /// # Errors
    /// When there is a DB query error.
    pub async fn files(&self, db: &DatabaseConnection) -> ModelResult<Vec<uploaded_files::Model>> {
        Ok(uploaded_files::Entity::find()
            .inner_join(grading_job_files::Entity)
            .filter(grading_job_files::Column::GradingJobId.eq(self.id))
            .order_by_asc(uploaded_files::Column::OriginalName)
            .all(db)
            .await?)
    }

    /// One student's graded submissions with their file names, newest first.
    /// Reference runs are left out.
    ///
    /// # Errors
    /// When there is a DB query error.
    pub async fn list_for_student(
        db: &DatabaseConnection,
        assignment_id: i64,
        student_id: i64,
    ) -> ModelResult<Vec<(Self, Vec<String>)>> {
        let jobs = Entity::find()
            .filter(Column::AssignmentId.eq(assignment_id))
            .filter(Column::SubmittedBy.eq(student_id))
            .filter(Column::ReferenceRun.eq(false))
            .order_by_desc(Column::CreatedAt)
            .order_by_desc(Column::Id)
            .all(db)
            .await?;
        let mut names: HashMap<i64, Vec<String>> = HashMap::new();
        let files = grading_job_files::Entity::find()
            .filter(grading_job_files::Column::GradingJobId.is_in(jobs.iter().map(|job| job.id)))
            .find_also_related(uploaded_files::Entity)
            .order_by_asc(uploaded_files::Column::OriginalName)
            .all(db)
            .await?;
        for (link, file) in files {
            let names = names.entry(link.grading_job_id).or_default();
            names.extend(file.map(|file| file.original_name));
        }
        Ok(jobs
            .into_iter()
            .map(|job| {
                let names = names.remove(&job.id).unwrap_or_default();
                (job, names)
            })
            .collect())
    }
}
