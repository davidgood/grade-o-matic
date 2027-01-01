use std::fmt;

use loco_rs::prelude::*;
use sea_orm::sea_query::OnConflict;
use serde::{Deserialize, Serialize};

pub use super::_entities::assignment_repository_setups::{
    self, ActiveModel, Column, Entity, Model,
};
use super::parse_docker_image;

/// The grading setup as an instructor types it.
#[derive(Debug, Default, Deserialize, Serialize)]
pub struct SetupForm {
    pub github_repository: String,
    pub commit_sha: String,
    #[serde(default)]
    pub docker_image: String,
    pub test_target: String,
    /// One `student/path -> repository/path` a line.
    pub file_mappings: String,
}

/// A well-formed grading setup. Whether GitHub has all of it is checked by
/// [`crate::github::Github::verify`].
#[derive(Debug)]
pub struct RepositorySetup {
    /// `owner/repository`.
    pub github_repository: String,
    pub commit_sha: String,
    /// Replaces the class default.
    pub docker_image: Option<String>,
    pub test_target: String,
    pub file_mappings: Vec<FileMapping>,
}

/// A student's path and the repository path it replaces, both without a
/// trailing slash.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
pub struct FileMapping {
    pub source: String,
    pub destination: String,
    pub directory: bool,
}

impl fmt::Display for FileMapping {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let slash = if self.directory { "/" } else { "" };
        write!(f, "{}{slash} -> {}{slash}", self.source, self.destination)
    }
}

const MAX_MAPPINGS: usize = 100;

fn problem<T>(message: impl Into<String>) -> Result<T> {
    Err(Error::BadRequest(message.into()))
}

impl SetupForm {
    /// # Errors
    /// `BadRequest` with a message for the instructor.
    pub fn parse(&self) -> Result<RepositorySetup> {
        let Some(github_repository) = parse_repository(&self.github_repository) else {
            return problem(
                "Enter a GitHub repository as owner/repository or \
                 https://github.com/owner/repository.",
            );
        };
        let commit_sha = self.commit_sha.trim().to_ascii_lowercase();
        if commit_sha.len() != 40 || !commit_sha.bytes().all(|b| b.is_ascii_hexdigit()) {
            return problem("Enter the full 40-character GitHub commit SHA.");
        }
        let test_target = self.test_target.trim();
        if !is_safe_path(test_target) {
            return problem("Enter a repository-relative test project or directory.");
        }
        Ok(RepositorySetup {
            github_repository,
            commit_sha,
            docker_image: parse_docker_image(&self.docker_image)?,
            test_target: test_target.to_string(),
            file_mappings: parse_mappings(&self.file_mappings)?,
        })
    }
}

impl TryFrom<&Model> for SetupForm {
    type Error = ModelError;

    fn try_from(setup: &Model) -> ModelResult<Self> {
        let mappings: Vec<_> = setup.mappings()?.iter().map(ToString::to_string).collect();
        Ok(Self {
            github_repository: setup.github_repository.clone(),
            commit_sha: setup.commit_sha.clone(),
            docker_image: setup.docker_image.clone().unwrap_or_default(),
            test_target: setup.test_target.clone(),
            file_mappings: mappings.join("\n"),
        })
    }
}

fn parse_repository(text: &str) -> Option<String> {
    let text = text.trim().trim_end_matches('/');
    let text = text.strip_prefix("https://github.com/").unwrap_or(text);
    let (owner, name) = text.split_once('/')?;
    let name = name.strip_suffix(".git").unwrap_or(name);
    let owner_is_valid = (1..=39).contains(&owner.len())
        && owner
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-');
    let name_is_valid = (1..=100).contains(&name.len())
        && !matches!(name, "." | "..")
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b));
    (owner_is_valid && name_is_valid).then(|| format!("{owner}/{name}"))
}

fn parse_mappings(text: &str) -> Result<Vec<FileMapping>> {
    let mut mappings: Vec<FileMapping> = Vec::new();
    for (index, line) in text.lines().enumerate() {
        if line.trim().is_empty() {
            continue;
        }
        let wrong = |message: &str| problem(format!("Mapping line {}. {message}", index + 1));
        let Some((source, destination)) = line.split_once("->") else {
            return wrong("Use student/path -> repository/path.");
        };
        let (source, destination) = (source.trim(), destination.trim());
        let directory = source.ends_with('/');
        let mapping = FileMapping {
            source: source.trim_end_matches('/').to_string(),
            destination: destination.trim_end_matches('/').to_string(),
            directory,
        };
        if directory != destination.ends_with('/')
            || !is_safe_path(&mapping.source)
            || !is_safe_path(&mapping.destination)
        {
            return wrong("Use safe relative paths and end both directory paths with a slash.");
        }
        if mappings.iter().any(|other| {
            overlap(&mapping.source, &other.source)
                || overlap(&mapping.destination, &other.destination)
        }) {
            return wrong("This mapping overlaps another source or destination.");
        }
        if mappings.len() == MAX_MAPPINGS {
            return problem(format!("Use at most {MAX_MAPPINGS} file mappings."));
        }
        mappings.push(mapping);
    }
    if mappings.is_empty() {
        return problem("Add at least one student file mapping.");
    }
    Ok(mappings)
}

/// Relative, unable to climb out of its folder, and never inside `.git`.
fn is_safe_path(path: &str) -> bool {
    path.len() <= 512
        && path.split('/').all(|part| {
            !part.is_empty()
                && !matches!(part, "." | "..")
                && !part.eq_ignore_ascii_case(".git")
                && part.trim() == part
                && part
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b" ._+-".contains(&b))
        })
}

/// Whether two paths are the same or one contains the other, on a file system
/// that may ignore case.
fn overlap(first: &str, second: &str) -> bool {
    let (first, second) = (first.to_ascii_lowercase(), second.to_ascii_lowercase());
    let contains = |outer: &str, inner: &str| {
        inner
            .strip_prefix(outer)
            .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
    };
    contains(&first, &second) || contains(&second, &first)
}

#[async_trait::async_trait]
impl ActiveModelBehavior for ActiveModel {
    async fn before_save<C>(self, _db: &C, insert: bool) -> std::result::Result<Self, DbErr>
    where
        C: ConnectionTrait,
    {
        if !insert && self.updated_at.is_unchanged() {
            let mut this = self;
            this.updated_at = ActiveValue::Set(chrono::Utc::now().into());
            Ok(this)
        } else {
            Ok(self)
        }
    }
}

impl Model {
    /// # Errors
    /// When there is a DB query error.
    pub async fn find_for_assignment(
        db: &DatabaseConnection,
        assignment_id: i64,
    ) -> ModelResult<Option<Self>> {
        Ok(Entity::find()
            .filter(Column::AssignmentId.eq(assignment_id))
            .one(db)
            .await?)
    }

    /// Saves a setup that GitHub has just confirmed, replacing any earlier one.
    ///
    /// # Errors
    /// When there is a DB error.
    pub async fn save_verified(
        db: &DatabaseConnection,
        assignment_id: i64,
        setup: &RepositorySetup,
    ) -> ModelResult<Self> {
        let now: DateTimeWithTimeZone = chrono::Utc::now().into();
        let mappings = serde_json::to_value(&setup.file_mappings).map_err(ModelError::wrap)?;
        Ok(Entity::insert(ActiveModel {
            assignment_id: ActiveValue::Set(assignment_id),
            github_repository: ActiveValue::Set(setup.github_repository.clone()),
            commit_sha: ActiveValue::Set(setup.commit_sha.clone()),
            docker_image: ActiveValue::Set(setup.docker_image.clone()),
            test_target: ActiveValue::Set(setup.test_target.clone()),
            file_mappings: ActiveValue::Set(mappings),
            verified_at: ActiveValue::Set(now),
            updated_at: ActiveValue::Set(now),
            ..Default::default()
        })
        .on_conflict(
            OnConflict::column(Column::AssignmentId)
                .update_columns([
                    Column::GithubRepository,
                    Column::CommitSha,
                    Column::DockerImage,
                    Column::TestTarget,
                    Column::FileMappings,
                    Column::VerifiedAt,
                    Column::UpdatedAt,
                ])
                .to_owned(),
        )
        .exec_with_returning(db)
        .await?)
    }

    /// # Errors
    /// When the stored mappings are not in the format this app writes.
    pub fn mappings(&self) -> ModelResult<Vec<FileMapping>> {
        serde_json::from_value(self.file_mappings.clone()).map_err(ModelError::wrap)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn form(commit: &str, mappings: &str) -> SetupForm {
        SetupForm {
            github_repository: "instructor/repo".into(),
            commit_sha: commit.into(),
            docker_image: String::new(),
            test_target: "tests/project".into(),
            file_mappings: mappings.into(),
        }
    }

    #[test]
    fn accepts_a_commit_and_disjoint_file_and_directory_mappings() {
        let setup = SetupForm {
            github_repository: "https://github.com/example/CS111.git".into(),
            docker_image: " mcr.microsoft.com/dotnet/sdk:11.0 ".into(),
            ..form(
                &"aB".repeat(20),
                "BankAccount.cs -> src/BankAccount.cs\r\n\r\nhelpers/ -> src/helpers/",
            )
        }
        .parse()
        .unwrap();
        assert_eq!(setup.github_repository, "example/CS111");
        assert_eq!(setup.commit_sha, "ab".repeat(20));
        let image = setup.docker_image.as_deref();
        assert_eq!(image, Some("mcr.microsoft.com/dotnet/sdk:11.0"));
        let lines: Vec<_> = setup
            .file_mappings
            .iter()
            .map(ToString::to_string)
            .collect();
        assert_eq!(
            lines,
            [
                "BankAccount.cs -> src/BankAccount.cs",
                "helpers/ -> src/helpers/"
            ]
        );
    }

    #[test]
    fn rejects_mutable_refs_unsafe_paths_and_overlapping_mappings() {
        let sha = "ab".repeat(20);
        assert!(form(&sha, "a -> b\nab -> bc").parse().is_ok());
        assert!(form("main", "a -> b").parse().is_err());
        for mappings in [
            "",
            "a",
            "a -> ../b",
            "/a -> b",
            "a -> b//c",
            "a -> .GiT/config",
            "a/ -> src/\nb -> SRC/b",
            "a -> b\nA -> c",
            "a/ -> src",
            "a -> b?ref=main",
        ] {
            let result = form(&sha, mappings).parse();
            assert!(result.is_err(), "{mappings:?} was accepted");
        }
        let lines = |count| {
            let lines: Vec<_> = (0..count).map(|n| format!("s{n} -> d{n}")).collect();
            lines.join("\n")
        };
        assert!(form(&sha, &lines(100)).parse().is_ok());
        assert!(form(&sha, &lines(101)).parse().is_err());
    }

    #[test]
    fn rejects_repositories_and_images_that_could_change_the_request() {
        let sha = "ab".repeat(20);
        for repository in [
            "repo",
            "a/b/c",
            "a/..",
            "a/b?x=1",
            "http://github.com/a/b",
            "a /b",
        ] {
            let form = SetupForm {
                github_repository: repository.into(),
                ..form(&sha, "a -> b")
            };
            assert!(form.parse().is_err(), "{repository:?} was accepted");
        }
        for image in ["--privileged", "a b", "image;ls", &"a".repeat(256)] {
            let form = SetupForm {
                docker_image: image.to_string(),
                ..form(&sha, "a -> b")
            };
            assert!(form.parse().is_err(), "{image:?} was accepted");
        }
    }
}
