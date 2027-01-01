use sea_orm::prelude::DateTimeWithTimeZone;
use ts_rs::TS;
use uuid::Uuid;

use crate::models::assignments::StudentAssignment;

#[derive(serde::Serialize, serde::Deserialize, TS)]
pub struct AssignmentDto {
    #[ts(type = "string")]
    pub id: Uuid,
    #[ts(type = "string")]
    pub class_id: Uuid,
    pub title: String,
    pub description: Option<String>,
    /// When it is due for the class.
    #[ts(type = "string | null")]
    pub due_at: Option<DateTimeWithTimeZone>,
    /// The caller's own extension, if they have one.
    #[ts(type = "string | null")]
    pub extension_due_at: Option<DateTimeWithTimeZone>,
    /// When it is due for the caller.
    #[ts(type = "string | null")]
    pub effective_due_at: Option<DateTimeWithTimeZone>,
    /// `hard_cutoff` or `soft_deadline`.
    pub deadline_type: String,
    pub points: Option<i16>,
}

impl AssignmentDto {
    #[must_use]
    pub fn new(class_id: Uuid, row: StudentAssignment) -> Self {
        let effective_due_at = row.effective_due_at();
        let assignment = row.assignment;
        Self {
            id: assignment.pid,
            class_id,
            title: assignment.title,
            description: assignment.description,
            due_at: assignment.due_at,
            extension_due_at: row.extension_due_at,
            effective_due_at,
            deadline_type: assignment.deadline_type.as_str().to_string(),
            points: assignment.points,
        }
    }
}

#[derive(serde::Serialize, serde::Deserialize, TS)]
pub struct SaveAssignment {
    pub title: String,
    pub description: Option<String>,
    #[ts(type = "string | null")]
    pub due_at: Option<DateTimeWithTimeZone>,
    /// `hard_cutoff` or `soft_deadline`.
    pub deadline_type: String,
    pub points: Option<i16>,
}

/// An assignment stays in the class it was created in.
#[derive(serde::Serialize, serde::Deserialize, TS)]
pub struct CreateAssignment {
    #[ts(type = "string")]
    pub class_id: Uuid,
    #[serde(flatten)]
    pub assignment: SaveAssignment,
}
