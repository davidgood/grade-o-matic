use serde::Serialize;
use uuid::Uuid;

use crate::models::{class_memberships, classes, users};

#[derive(Debug, Serialize)]
pub struct ClassView {
    pub pid: Uuid,
    pub title: String,
    pub term: Option<String>,
    pub description: Option<String>,
    /// Whether the person looking at it may change it.
    pub can_manage: bool,
}

impl ClassView {
    #[must_use]
    pub fn new(class: &classes::Model, viewer: &users::Model) -> Self {
        Self {
            pid: class.pid,
            title: class.title.clone(),
            term: class.term.clone(),
            description: class.description.clone(),
            can_manage: class.is_managed_by(viewer),
        }
    }
}

/// Someone on a class roster.
#[derive(Debug, Serialize)]
pub struct MemberView {
    pub membership_pid: Uuid,
    pub name: String,
    pub email: String,
    pub role: &'static str,
}

impl MemberView {
    #[must_use]
    pub fn new(membership: &class_memberships::Model, user: &users::Model) -> Self {
        Self {
            membership_pid: membership.pid,
            name: user.display_name().to_string(),
            email: user.email.clone(),
            role: membership.role.as_str(),
        }
    }
}

/// A student who could be added to a class.
#[derive(Debug, Serialize)]
pub struct StudentOption {
    pub pid: Uuid,
    pub name: String,
    pub email: String,
}

impl From<&users::Model> for StudentOption {
    fn from(user: &users::Model) -> Self {
        Self {
            pid: user.pid,
            name: user.display_name().to_string(),
            email: user.email.clone(),
        }
    }
}
