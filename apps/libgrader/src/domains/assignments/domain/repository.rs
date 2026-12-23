use super::model::{
    Assignment, AssignmentAttachment, AssignmentWithAttachmentCount, StudentAssignmentExtension,
    StudentAssignmentSubmission,
};
use crate::domains::assignments::dto::assignment_dto::{
    CreateAssignmentDto, UpdateAssignmentDto, UpsertStudentAssignmentExtensionDto,
};
use crate::grading::instructor_setup::RepositorySetup;
use crate::grading::{GradingConfig, GradingResult, PythonSuite};
use async_trait::async_trait;
use sqlx::PgPool;
use uuid::Uuid;

#[async_trait]
pub trait AssignmentRepositoryTrait: Send + Sync {
    fn new(pool: PgPool) -> Self
    where
        Self: Sized;

    async fn find_all(&self) -> Result<Vec<Assignment>, sqlx::Error>;
    async fn find_by_class_id(&self, class_id: Uuid) -> Result<Vec<Assignment>, sqlx::Error>;
    async fn find_by_class_id_for_student(
        &self,
        class_id: Uuid,
        student_id: Uuid,
    ) -> Result<Vec<Assignment>, sqlx::Error>;

    async fn find_by_class_id_with_attachment_count(
        &self,
        class_id: Uuid,
    ) -> Result<Vec<AssignmentWithAttachmentCount>, sqlx::Error>;

    async fn find_by_id(&self, id: Uuid) -> Result<Option<Assignment>, sqlx::Error>;
    async fn find_by_id_for_student(
        &self,
        id: Uuid,
        student_id: Uuid,
    ) -> Result<Option<Assignment>, sqlx::Error>;
    async fn class_docker_image(&self, _class_id: Uuid) -> Result<Option<String>, sqlx::Error> {
        Ok(None)
    }
    async fn save_class_docker_image(
        &self,
        _class_id: Uuid,
        _image: Option<String>,
    ) -> Result<(), sqlx::Error> {
        Err(sqlx::Error::RowNotFound)
    }
    async fn repository_setup(
        &self,
        _assignment_id: Uuid,
    ) -> Result<Option<RepositorySetup>, sqlx::Error> {
        Ok(None)
    }
    async fn save_repository_setup(
        &self,
        _assignment_id: Uuid,
        _setup: RepositorySetup,
    ) -> Result<(), sqlx::Error> {
        Err(sqlx::Error::RowNotFound)
    }

    async fn grading_config(
        &self,
        _assignment_id: Uuid,
    ) -> Result<Option<GradingConfig>, sqlx::Error> {
        Ok(None)
    }

    async fn save_grading_suite(
        &self,
        _assignment_id: Uuid,
        _suite: PythonSuite,
    ) -> Result<(), sqlx::Error> {
        Err(sqlx::Error::RowNotFound)
    }

    async fn set_grading_enabled(
        &self,
        _assignment_id: Uuid,
        _enabled: bool,
    ) -> Result<bool, sqlx::Error> {
        Ok(false)
    }

    async fn grading_results(
        &self,
        _assignment_id: Uuid,
        _student_id: Uuid,
        _reference_run: bool,
    ) -> Result<Vec<GradingResult>, sqlx::Error> {
        Ok(Vec::new())
    }

    async fn submit_files(
        &self,
        assignment_id: Uuid,
        submitter: Uuid,
        file_ids: &[Uuid],
        reference_run: bool,
    ) -> Result<(), sqlx::Error> {
        if reference_run {
            return Err(sqlx::Error::RowNotFound);
        }
        for file_id in file_ids {
            self.add_attachment(assignment_id, *file_id, submitter)
                .await?;
        }
        Ok(())
    }

    async fn list_attachments(
        &self,
        assignment_id: Uuid,
    ) -> Result<Vec<AssignmentAttachment>, sqlx::Error>;
    async fn list_student_submission_history(
        &self,
        assignment_id: Uuid,
        student_id: Uuid,
    ) -> Result<Vec<StudentAssignmentSubmission>, sqlx::Error>;
    async fn list_student_extensions(
        &self,
        assignment_id: Uuid,
    ) -> Result<Vec<StudentAssignmentExtension>, sqlx::Error>;
    async fn upsert_student_extension(
        &self,
        extension: UpsertStudentAssignmentExtensionDto,
    ) -> Result<StudentAssignmentExtension, sqlx::Error>;
    async fn delete_student_extension(
        &self,
        assignment_id: Uuid,
        student_id: Uuid,
    ) -> Result<bool, sqlx::Error>;

    async fn add_attachment(
        &self,
        assignment_id: Uuid,
        file_id: Uuid,
        created_by: Uuid,
    ) -> Result<(), sqlx::Error>;

    async fn remove_attachment(
        &self,
        assignment_id: Uuid,
        file_id: Uuid,
    ) -> Result<bool, sqlx::Error>;

    async fn create(&self, assignment: CreateAssignmentDto) -> Result<Uuid, sqlx::Error>;

    async fn update(
        &self,
        id: Uuid,
        assignment: UpdateAssignmentDto,
    ) -> Result<Option<Assignment>, sqlx::Error>;

    async fn delete(&self, id: Uuid) -> Result<bool, sqlx::Error>;
}
