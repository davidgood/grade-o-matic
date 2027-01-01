use sea_orm::prelude::DateTimeWithTimeZone;
use ts_rs::TS;
use uuid::Uuid;

use crate::models::classes;

#[derive(serde::Serialize, serde::Deserialize, TS)]
pub struct ClassDto {
    #[ts(type = "string")]
    pub id: Uuid,
    pub title: String,
    pub description: Option<String>,
    pub term: Option<String>,
    /// Missing only if the owner's account vanished while this was read.
    #[ts(type = "string | null")]
    pub owner_id: Option<Uuid>,
    #[ts(type = "string")]
    pub created_at: DateTimeWithTimeZone,
    #[ts(type = "string")]
    pub updated_at: DateTimeWithTimeZone,
}

impl ClassDto {
    #[must_use]
    pub fn new(class: classes::Model, owner_id: Option<Uuid>) -> Self {
        Self {
            id: class.pid,
            title: class.title,
            description: class.description,
            term: class.term,
            owner_id,
            created_at: class.created_at,
            updated_at: class.updated_at,
        }
    }
}

/// What a client may send to create or change a class. Who created or changed
/// it always comes from the login, never from the request.
#[derive(serde::Serialize, serde::Deserialize, TS)]
pub struct SaveClass {
    pub title: String,
    pub description: Option<String>,
    pub term: Option<String>,
    /// The owner, for admins only. Left out, a new class belongs to whoever
    /// creates it and an existing one keeps its owner.
    #[ts(type = "string | null")]
    pub owner_id: Option<Uuid>,
}
