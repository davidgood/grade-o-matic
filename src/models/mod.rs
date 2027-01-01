// sea-orm writes `pub enum Relation {}` for tables with no relations, and
// `cargo loco db entities` rewrites these files, so the allow lives here.
// `unknown_lints` keeps toolchains older than the `empty_enums` lint quiet.
#[allow(unknown_lints, clippy::empty_enums)]
pub mod _entities;
pub mod assignment_attachments;
pub mod assignment_grading_configs;
pub mod assignment_repository_setups;
pub mod assignment_student_extensions;
pub mod assignments;
pub mod class_memberships;
pub mod classes;
pub mod github_credentials;
pub mod grading_job_files;
pub mod grading_jobs;
pub mod uploaded_files;
pub mod users;

use loco_rs::{Error, Result};
use sea_orm::Iterable;

pub use _entities::sea_orm_active_enums::{
    AssignmentDeadlineType, ClassMembershipRole, GradingStatus, UserRole,
};

// The names forms and templates use, the same ones the database stores.
impl UserRole {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Admin => "admin",
            Self::Instructor => "instructor",
            Self::Ta => "ta",
            Self::Student => "student",
        }
    }

    #[must_use]
    pub fn parse(name: &str) -> Option<Self> {
        Self::iter().find(|role| role.as_str() == name)
    }
}

impl ClassMembershipRole {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Ta => "ta",
            Self::Student => "student",
        }
    }

    #[must_use]
    pub fn parse(name: &str) -> Option<Self> {
        Self::iter().find(|role| role.as_str() == name)
    }

    /// Whether an account of this kind can hold the role. A student may assist
    /// in a class, but a TA account has no student pages to hand work in on.
    #[must_use]
    pub const fn suits(self, account: UserRole) -> bool {
        match self {
            Self::Student => matches!(account, UserRole::Student),
            Self::Ta => matches!(account, UserRole::Student | UserRole::Ta),
        }
    }
}

impl AssignmentDeadlineType {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::HardCutoff => "hard_cutoff",
            Self::SoftDeadline => "soft_deadline",
        }
    }

    #[must_use]
    pub fn parse(name: &str) -> Option<Self> {
        Self::iter().find(|kind| kind.as_str() == name)
    }
}

/// Reads a Docker image reference; blank text means none.
///
/// # Errors
/// `BadRequest` when it is not one. It must not start with a dash, which
/// Docker would take for an option.
pub fn parse_docker_image(text: &str) -> Result<Option<String>> {
    let image = text.trim();
    if image.is_empty() {
        return Ok(None);
    }
    if image.len() > 255
        || !image.starts_with(|c: char| c.is_ascii_alphanumeric())
        || !image
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-/:@".contains(&b))
    {
        return Err(Error::BadRequest(
            "Enter a Docker image reference such as mcr.microsoft.com/dotnet/sdk:11.0.".into(),
        ));
    }
    Ok(Some(image.to_string()))
}

/// Shared validation: text that must contain something other than whitespace.
fn not_blank(text: &str) -> std::result::Result<(), validator::ValidationError> {
    if text.trim().is_empty() {
        return Err(validator::ValidationError::new("blank"));
    }
    Ok(())
}
