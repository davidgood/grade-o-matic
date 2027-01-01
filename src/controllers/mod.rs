pub mod admin_users;
pub mod assignments;
pub mod auth;
pub mod class_memberships;
pub mod classes;
pub mod files;
pub mod github_settings;
pub mod guards;
pub mod instructor_assignments;
pub mod instructor_classes;
pub mod page;
pub mod sessions;
pub mod students;
pub mod users;

/// Optional form text: surrounding space removed, and nothing at all if that
/// leaves it empty.
fn trimmed(text: &str) -> Option<String> {
    let text = text.trim();
    (!text.is_empty()).then(|| text.to_string())
}
