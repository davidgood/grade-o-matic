use crate::common::error::AppError;
use crate::domains::assignments::domain::model::{
    AssignmentAttachment, StudentAssignmentSubmission,
};
use crate::domains::assignments::dto::assignment_dto::{
    AssignmentDto, AssignmentWithAttachmentCountDto, CreateAssignmentDto,
    StudentAssignmentExtensionDto, UpdateAssignmentDto, UpsertStudentAssignmentExtensionDto,
};
use crate::grading::instructor_setup::RepositorySetup;
use crate::grading::{GradingConfig, GradingResult, PythonSuite};
use uuid::Uuid;

use async_trait::async_trait;
use sqlx::PgPool;
use std::sync::Arc;

#[async_trait]
pub trait AssignmentServiceTrait: Send + Sync {
    fn create_service(pool: PgPool) -> Arc<dyn AssignmentServiceTrait>
    where
        Self: Sized;

    async fn list(&self) -> Result<Vec<AssignmentDto>, AppError>;
    async fn list_by_class(&self, class_id: uuid::Uuid) -> Result<Vec<AssignmentDto>, AppError>;
    async fn list_by_class_for_student(
        &self,
        class_id: uuid::Uuid,
        student_id: uuid::Uuid,
    ) -> Result<Vec<AssignmentDto>, AppError>;

    async fn list_by_class_with_attachment_count(
        &self,
        class_id: uuid::Uuid,
    ) -> Result<Vec<AssignmentWithAttachmentCountDto>, AppError>;

    async fn class_docker_image(&self, _class_id: Uuid) -> Result<Option<String>, AppError> {
        Ok(None)
    }
    async fn save_class_docker_image(
        &self,
        _class_id: Uuid,
        _image: Option<String>,
    ) -> Result<(), AppError> {
        Err(AppError::InternalError)
    }
    async fn repository_setup(
        &self,
        _assignment_id: Uuid,
    ) -> Result<Option<RepositorySetup>, AppError> {
        Ok(None)
    }
    async fn save_repository_setup(
        &self,
        _assignment_id: Uuid,
        _setup: RepositorySetup,
    ) -> Result<(), AppError> {
        Err(AppError::InternalError)
    }

    async fn grading_config(
        &self,
        _assignment_id: Uuid,
    ) -> Result<Option<GradingConfig>, AppError> {
        Ok(None)
    }

    async fn save_grading_suite(
        &self,
        _assignment_id: Uuid,
        _suite: PythonSuite,
    ) -> Result<(), AppError> {
        Err(AppError::InternalError)
    }

    async fn set_grading_enabled(
        &self,
        _assignment_id: Uuid,
        _enabled: bool,
    ) -> Result<bool, AppError> {
        Ok(false)
    }

    async fn grading_results(
        &self,
        _assignment_id: Uuid,
        _student_id: Uuid,
        _reference_run: bool,
    ) -> Result<Vec<GradingResult>, AppError> {
        Ok(Vec::new())
    }

    async fn submit_files(
        &self,
        assignment_id: Uuid,
        submitter: Uuid,
        file_ids: &[Uuid],
        reference_run: bool,
    ) -> Result<(), AppError> {
        if reference_run {
            return Err(AppError::InternalError);
        }
        for file_id in file_ids {
            self.attach_file(assignment_id, *file_id, submitter).await?;
        }
        Ok(())
    }

    async fn list_attachments(
        &self,
        assignment_id: uuid::Uuid,
    ) -> Result<Vec<AssignmentAttachment>, AppError>;
    async fn list_student_submission_history(
        &self,
        assignment_id: uuid::Uuid,
        student_id: uuid::Uuid,
    ) -> Result<Vec<StudentAssignmentSubmission>, AppError>;
    async fn list_student_extensions(
        &self,
        assignment_id: uuid::Uuid,
    ) -> Result<Vec<StudentAssignmentExtensionDto>, AppError>;
    async fn upsert_student_extension(
        &self,
        extension: UpsertStudentAssignmentExtensionDto,
    ) -> Result<StudentAssignmentExtensionDto, AppError>;
    async fn delete_student_extension(
        &self,
        assignment_id: uuid::Uuid,
        student_id: uuid::Uuid,
    ) -> Result<bool, AppError>;
    async fn attach_file(
        &self,
        assignment_id: uuid::Uuid,
        file_id: uuid::Uuid,
        created_by: uuid::Uuid,
    ) -> Result<(), AppError>;
    async fn remove_file(
        &self,
        assignment_id: uuid::Uuid,
        file_id: uuid::Uuid,
    ) -> Result<bool, AppError>;

    async fn find_by_id(&self, id: uuid::Uuid) -> Result<Option<AssignmentDto>, AppError>;
    async fn find_by_id_for_student(
        &self,
        id: uuid::Uuid,
        student_id: uuid::Uuid,
    ) -> Result<Option<AssignmentDto>, AppError>;

    async fn create(&self, assignment: CreateAssignmentDto) -> Result<AssignmentDto, AppError>;

    async fn update(&self, assignment: UpdateAssignmentDto) -> Result<AssignmentDto, AppError>;

    async fn delete(&self, id: uuid::Uuid) -> Result<String, AppError>;
}
