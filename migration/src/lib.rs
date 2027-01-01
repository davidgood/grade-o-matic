#![allow(elided_lifetimes_in_paths)]
#![allow(clippy::wildcard_imports)]
pub use sea_orm_migration::prelude::*;
mod m20220101_000001_users;

mod m20270101_034830_classes;
mod m20270101_040241_class_memberships;
mod m20270101_040242_add_role_and_username_to_users;
mod m20270101_040243_add_ownership_to_classes;
mod m20270101_040244_assignments;
mod m20270101_040245_assignment_student_extensions;
mod m20270101_040246_uploaded_files;
mod m20270101_040247_assignment_attachments;
mod m20270101_051500_add_is_submission_to_assignment_attachments;
mod m20270101_060000_add_docker_image_to_classes;
mod m20270101_060001_assignment_repository_setups;
mod m20270101_060002_github_credentials;
mod m20270101_070000_assignment_grading_configs;
mod m20270101_070001_grading_jobs;
mod m20270101_070002_grading_job_files;
mod m20270101_080000_remove_modified_at_from_classes;
pub struct Migrator;

#[async_trait::async_trait]
impl MigratorTrait for Migrator {
    fn migrations() -> Vec<Box<dyn MigrationTrait>> {
        vec![
            Box::new(m20220101_000001_users::Migration),
            Box::new(m20270101_034830_classes::Migration),
            Box::new(m20270101_040241_class_memberships::Migration),
            Box::new(m20270101_040242_add_role_and_username_to_users::Migration),
            Box::new(m20270101_040243_add_ownership_to_classes::Migration),
            Box::new(m20270101_040244_assignments::Migration),
            Box::new(m20270101_040245_assignment_student_extensions::Migration),
            Box::new(m20270101_040246_uploaded_files::Migration),
            Box::new(m20270101_040247_assignment_attachments::Migration),
            Box::new(m20270101_051500_add_is_submission_to_assignment_attachments::Migration),
            Box::new(m20270101_060000_add_docker_image_to_classes::Migration),
            Box::new(m20270101_060001_assignment_repository_setups::Migration),
            Box::new(m20270101_060002_github_credentials::Migration),
            Box::new(m20270101_070000_assignment_grading_configs::Migration),
            Box::new(m20270101_070001_grading_jobs::Migration),
            Box::new(m20270101_070002_grading_job_files::Migration),
            Box::new(m20270101_080000_remove_modified_at_from_classes::Migration),
            // inject-above (do not remove this comment)
        ]
    }
}
