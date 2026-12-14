use serde::{Deserialize, Serialize};
use sqlx::types::Json;

use crate::common::error::AppError;

#[derive(Debug, Serialize, Deserialize, sqlx::FromRow)]
pub struct RepositorySetup {
    pub github_repository: String,
    pub commit_sha: String,
    pub docker_image: Option<String>,
    pub test_target: String,
    pub file_mappings: Json<Vec<FileMapping>>,
    pub verified_at: Option<chrono::DateTime<chrono::Utc>>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct FileMapping {
    pub source: String,
    pub destination: String,
    pub directory: bool,
}

impl RepositorySetup {
    pub fn parse(
        repository: &str,
        commit: &str,
        image: &str,
        test_target: &str,
        mappings: &str,
    ) -> Result<Self, AppError> {
        let repository = repository.trim().trim_end_matches('/');
        let repository = repository
            .strip_prefix("https://github.com/")
            .unwrap_or(repository);
        let Some((owner, repo)) = repository.split_once('/') else {
            return Err(invalid_repository());
        };
        let repo = repo.strip_suffix(".git").unwrap_or(repo);
        if owner.is_empty()
            || owner.len() > 39
            || repo.is_empty()
            || repo.len() > 100
            || !owner
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-')
            || !repo
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
            || matches!(repo, "." | "..")
        {
            return Err(invalid_repository());
        }
        let commit_sha = commit.trim().to_ascii_lowercase();
        if commit_sha.len() != 40 || !commit_sha.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(AppError::ValidationError(
                "Enter the full 40-character GitHub commit SHA.".into(),
            ));
        }
        let test_target = test_target.trim();
        if !valid_path(test_target) {
            return Err(AppError::ValidationError(
                "Enter a repository-relative test project or directory.".into(),
            ));
        }
        let mut file_mappings: Vec<FileMapping> = Vec::new();
        for (index, line) in mappings.lines().enumerate() {
            if line.trim().is_empty() {
                continue;
            }
            let Some((source, destination)) = line.split_once("->") else {
                return Err(mapping_error(index, "Use student/path -> repository/path."));
            };
            let (source, destination) = (source.trim(), destination.trim());
            let directory = source.ends_with('/');
            let (source, target) = (
                source.trim_end_matches('/'),
                destination.trim_end_matches('/'),
            );
            if directory != destination.ends_with('/') || !valid_path(source) || !valid_path(target)
            {
                return Err(mapping_error(
                    index,
                    "Use safe relative paths and end both directory paths with a slash.",
                ));
            }
            if file_mappings.iter().any(|mapping| {
                paths_overlap(source, &mapping.source)
                    || paths_overlap(target, &mapping.destination)
            }) {
                return Err(mapping_error(
                    index,
                    "This mapping overlaps another source or destination.",
                ));
            }
            file_mappings.push(FileMapping {
                source: source.to_owned(),
                destination: target.to_owned(),
                directory,
            });
            if file_mappings.len() > 100 {
                return Err(AppError::ValidationError(
                    "Use at most 100 file mappings.".into(),
                ));
            }
        }
        if file_mappings.is_empty() {
            return Err(AppError::ValidationError(
                "Add at least one student file mapping.".into(),
            ));
        }
        Ok(Self {
            github_repository: format!("{owner}/{repo}"),
            commit_sha,
            docker_image: optional_image(image)?,
            test_target: test_target.to_owned(),
            file_mappings: Json(file_mappings),
            verified_at: None,
        })
    }

    pub fn mapping_text(&self) -> String {
        self.file_mappings
            .iter()
            .map(|mapping| {
                let suffix = if mapping.directory { "/" } else { "" };
                format!(
                    "{}{suffix} -> {}{suffix}",
                    mapping.source, mapping.destination
                )
            })
            .collect::<Vec<_>>()
            .join("\n")
    }
}

pub fn optional_image(image: &str) -> Result<Option<String>, AppError> {
    let image = image.trim();
    if image.is_empty() {
        return Ok(None);
    }
    if image.len() > 255
        || !image.starts_with(|c: char| c.is_ascii_alphanumeric())
        || !image
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-/:@".contains(&b))
    {
        return Err(AppError::ValidationError(
            "Enter a Docker image reference such as mcr.microsoft.com/dotnet/sdk:11.0.".into(),
        ));
    }
    Ok(Some(image.to_owned()))
}

fn valid_path(path: &str) -> bool {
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

fn paths_overlap(first: &str, second: &str) -> bool {
    let first = first.to_ascii_lowercase();
    let second = second.to_ascii_lowercase();
    first == second
        || first
            .strip_prefix(&second)
            .is_some_and(|suffix| suffix.starts_with('/'))
        || second
            .strip_prefix(&first)
            .is_some_and(|suffix| suffix.starts_with('/'))
}

fn invalid_repository() -> AppError {
    AppError::ValidationError(
        "Enter a GitHub repository as owner/repository or https://github.com/owner/repository."
            .into(),
    )
}

fn mapping_error(index: usize, message: &str) -> AppError {
    AppError::ValidationError(format!("Mapping line {}. {message}", index + 1))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_a_commit_and_disjoint_file_and_directory_mappings() {
        let setup = RepositorySetup::parse(
            "https://github.com/example/CS111.git",
            &"aB".repeat(20),
            "mcr.microsoft.com/dotnet/sdk:11.0",
            "tests/Banking.Tests.csproj",
            "BankAccount.cs -> src/BankAccount.cs\nhelpers/ -> src/helpers/",
        )
        .unwrap();
        assert_eq!(setup.github_repository, "example/CS111");
        assert_eq!(setup.commit_sha, "ab".repeat(20));
        assert!(setup.file_mappings.0[1].directory);
        assert!(setup.mapping_text().ends_with("helpers/ -> src/helpers/"));
    }

    #[test]
    fn rejects_mutable_refs_unsafe_destinations_and_overlapping_overlays() {
        let parse = |commit, mappings| {
            RepositorySetup::parse("instructor/repo", commit, "", "tests/project", mappings)
        };
        let sha = "ab".repeat(20);
        assert!(parse("main", "a -> b").is_err());
        assert!(parse(&sha, "a -> ../b").is_err());
        assert!(parse(&sha, "a -> .GiT/config").is_err());
        assert!(parse(&sha, "a/ -> src/\nb -> SRC/b").is_err());
        assert!(parse(&sha, "a/ -> src").is_err());
    }
}
