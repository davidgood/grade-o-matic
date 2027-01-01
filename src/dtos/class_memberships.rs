use sea_orm::prelude::DateTimeWithTimeZone;
use ts_rs::TS;
use uuid::Uuid;

use crate::models::class_memberships;

#[derive(serde::Serialize, serde::Deserialize, TS)]
pub struct ClassMembershipDto {
    #[ts(type = "string")]
    pub id: Uuid,
    #[ts(type = "string")]
    pub class_id: Uuid,
    #[ts(type = "string")]
    pub user_id: Uuid,
    /// `student` or `ta`.
    pub role: String,
    #[ts(type = "string")]
    pub created_at: DateTimeWithTimeZone,
}

impl ClassMembershipDto {
    #[must_use]
    pub fn new(membership: &class_memberships::Model, class_id: Uuid, user_id: Uuid) -> Self {
        Self {
            id: membership.pid,
            class_id,
            user_id,
            role: membership.role.as_str().to_string(),
            created_at: membership.created_at,
        }
    }
}

#[derive(serde::Serialize, serde::Deserialize, TS)]
pub struct CreateClassMembership {
    #[ts(type = "string")]
    pub class_id: Uuid,
    #[ts(type = "string")]
    pub user_id: Uuid,
    /// `student` or `ta`.
    pub role: String,
}

#[derive(serde::Serialize, serde::Deserialize, TS)]
pub struct ChangeClassMembership {
    /// `student` or `ta`.
    pub role: String,
}
