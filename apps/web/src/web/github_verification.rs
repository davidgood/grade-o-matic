use std::{collections::HashMap, time::Duration};

use libgrader::grading::instructor_setup::RepositorySetup;
use reqwest::{Client, StatusCode, redirect::Policy};
use serde::{Deserialize, de::DeserializeOwned};
use uuid::Uuid;

use crate::common::error::AppError;

const MAX_RESPONSE_BYTES: usize = 8 * 1024 * 1024;

#[derive(Deserialize)]
struct GitCommit {
    sha: String,
    tree: GitObject,
}

#[derive(Deserialize)]
struct GitObject {
    sha: String,
}

#[derive(Deserialize)]
struct GitTree {
    truncated: bool,
    tree: Vec<TreeEntry>,
}

#[derive(Deserialize)]
struct TreeEntry {
    path: String,
    mode: String,
}

fn client() -> Result<Client, AppError> {
    Client::builder()
        .https_only(true)
        .redirect(Policy::none())
        .user_agent("Grade-O-Matic")
        .timeout(Duration::from_secs(8))
        .build()
        .map_err(|_| AppError::InternalError)
}

pub(super) async fn authenticated_login(token: &str) -> Result<String, AppError> {
    #[derive(Deserialize)]
    struct Account {
        login: String,
    }
    let account: Account = get(&client()?, "https://api.github.com/user", Some(token)).await?;
    Ok(account.login)
}

pub async fn verify(
    class_id: Uuid,
    setup: &RepositorySetup,
    personal: Option<&str>,
) -> Result<(), AppError> {
    let client = client()?;
    // Never retry a rejected personal credential using a server credential.
    let fallback = if personal.is_none() {
        repository_token(class_id, &setup.github_repository)?
    } else {
        None
    };
    let token = personal.or(fallback.as_deref());
    let base = format!(
        "https://api.github.com/repos/{}/git",
        setup.github_repository
    );
    let commit: GitCommit = get(
        &client,
        &format!("{base}/commits/{}", setup.commit_sha),
        token,
    )
    .await?;
    if commit.sha != setup.commit_sha
        || commit.tree.sha.len() != 40
        || !commit.tree.sha.bytes().all(|byte| byte.is_ascii_hexdigit())
    {
        return Err(invalid("GitHub returned an unexpected commit or tree."));
    }
    let tree: GitTree = get(
        &client,
        &format!("{base}/trees/{}?recursive=1", commit.tree.sha),
        token,
    )
    .await?;
    verify_paths(setup, tree)
}

fn repository_token(class_id: Uuid, repository: &str) -> Result<Option<String>, AppError> {
    let Some(allowlist) = std::env::var_os("GRADER_GITHUB_CLASS_REPOSITORIES") else {
        return Ok(None);
    };
    let allowlist: HashMap<Uuid, Vec<String>> =
        serde_json::from_str(allowlist.to_str().ok_or(AppError::InternalError)?)
            .map_err(|_| AppError::InternalError)?;
    if allowlist.get(&class_id).is_some_and(|repos| {
        repos
            .iter()
            .any(|allowed| allowed.eq_ignore_ascii_case(repository))
    }) {
        let token = std::env::var("GRADER_GITHUB_TOKEN")
            .ok()
            .filter(|token| !token.trim().is_empty())
            .ok_or_else(|| {
                invalid("GitHub authentication is missing for this class repository.")
            })?;
        return Ok(Some(token));
    }
    Ok(None)
}

async fn get<T: DeserializeOwned>(
    client: &Client,
    url: &str,
    token: Option<&str>,
) -> Result<T, AppError> {
    let mut request = client
        .get(url)
        .header("Accept", "application/vnd.github+json")
        .header("X-GitHub-Api-Version", "2022-11-28");
    if let Some(token) = token {
        request = request.bearer_auth(token);
    }
    let mut response = request.send().await.map_err(|_| unavailable())?;
    match response.status() {
        StatusCode::OK => {}
        StatusCode::NOT_FOUND => {
            return Err(invalid(
                "GitHub could not find this repository or commit with the configured access. Check the SHA and private repository access.",
            ));
        }
        StatusCode::UNAUTHORIZED => {
            return Err(invalid(
                "GitHub rejected the token. Check whether it expired or was revoked.",
            ));
        }
        StatusCode::FORBIDDEN | StatusCode::TOO_MANY_REQUESTS => {
            return Err(invalid(
                "GitHub denied or rate-limited verification. Check repository access or try again later.",
            ));
        }
        status if status.is_redirection() => {
            return Err(invalid(
                "GitHub redirected this request. Enter the repository's current owner and name.",
            ));
        }
        _ => return Err(unavailable()),
    }
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|_| unavailable())? {
        if body.len() + chunk.len() > MAX_RESPONSE_BYTES {
            return Err(invalid(
                "The GitHub tree exceeded the verification size limit.",
            ));
        }
        body.extend_from_slice(&chunk);
    }
    serde_json::from_slice(&body).map_err(|_| unavailable())
}

fn verify_paths(setup: &RepositorySetup, tree: GitTree) -> Result<(), AppError> {
    if tree.truncated {
        return Err(invalid(
            "GitHub returned an incomplete tree. This repository is too large to verify.",
        ));
    }
    let paths: HashMap<_, _> = tree
        .tree
        .iter()
        .map(|entry| (entry.path.as_str(), entry.mode.as_str()))
        .collect();
    if !matches!(
        paths.get(setup.test_target.as_str()),
        Some(&("100644" | "100755" | "040000"))
    ) {
        return Err(invalid(&format!(
            "Test target '{}' is not a regular file or directory at this commit.",
            setup.test_target
        )));
    }
    for mapping in &setup.file_mappings.0 {
        let mode = paths.get(mapping.destination.as_str()).copied();
        let exists = if mapping.directory {
            mode == Some("040000")
        } else {
            matches!(mode, Some("100644" | "100755"))
        };
        if !exists {
            let expected = if mapping.directory {
                "directory"
            } else {
                "regular file"
            };
            return Err(invalid(&format!(
                "Mapping destination '{}' must be a {expected} at this commit.",
                mapping.destination
            )));
        }
    }
    Ok(())
}

fn invalid(message: &str) -> AppError {
    AppError::ValidationError(message.into())
}

fn unavailable() -> AppError {
    invalid("GitHub verification is unavailable. Try again before saving.")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn verifies_exact_paths_and_rejects_symlinks_and_partial_trees() {
        let setup = RepositorySetup::parse(
            "cs/course",
            &"ab".repeat(20),
            "",
            "tests/check.csproj",
            "answers/ -> src/\nBank.cs -> starter/Bank.cs",
        )
        .unwrap();
        let mut tree = GitTree {
            truncated: false,
            tree: [
                ("tests/check.csproj", "100644"),
                ("src", "040000"),
                ("starter/Bank.cs", "100755"),
            ]
            .map(|(path, mode)| TreeEntry {
                path: path.into(),
                mode: mode.into(),
            })
            .into(),
        };
        assert!(verify_paths(&setup, tree).is_ok());
        tree = GitTree {
            truncated: false,
            tree: [
                ("tests/check.csproj", "100644"),
                ("src", "040000"),
                ("starter/Bank.cs", "120000"),
            ]
            .map(|(path, mode)| TreeEntry {
                path: path.into(),
                mode: mode.into(),
            })
            .into(),
        };
        assert!(verify_paths(&setup, tree).is_err());
        assert!(
            verify_paths(
                &setup,
                GitTree {
                    truncated: true,
                    tree: Vec::new()
                }
            )
            .is_err()
        );
    }
}
