use sea_orm::prelude::DateTimeWithTimeZone;
use ts_rs::TS;
use uuid::Uuid;

use crate::models::users;

#[derive(serde::Serialize, serde::Deserialize, TS)]
pub struct UserDto {
    #[ts(type = "string")]
    pub id: Uuid,
    pub username: Option<String>,
    pub name: String,
    pub email: String,
    /// `admin`, `instructor`, `ta` or `student`.
    pub role: String,
    #[ts(type = "string")]
    pub created_at: DateTimeWithTimeZone,
}

impl From<users::Model> for UserDto {
    fn from(user: users::Model) -> Self {
        Self {
            id: user.pid,
            username: user.username,
            name: user.name,
            email: user.email,
            role: user.role.as_str().to_string(),
            created_at: user.created_at,
        }
    }
}

#[derive(serde::Deserialize, TS)]
pub struct CreateUser {
    pub username: String,
    pub email: String,
    pub password: String,
    /// `admin`, `instructor`, `ta` or `student`.
    pub role: String,
}

#[derive(serde::Deserialize, TS)]
pub struct UpdateUser {
    pub username: String,
    pub email: String,
}
