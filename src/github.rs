//! Read-only checks against the GitHub API. Problems a person can act on come
//! back as [`Error::BadRequest`], whose message is meant to be shown.
use std::{collections::HashMap, time::Duration};

use loco_rs::{Error, Result, app::AppContext};
use reqwest::{Client, StatusCode, redirect::Policy};
use serde::{Deserialize, de::DeserializeOwned};
use uuid::Uuid;

use crate::{
    models::assignment_repository_setups::RepositorySetup, settings::GithubSettings,
    token_cipher::TokenCipher,
};

const API: &str = "https://api.github.com";
const MAX_RESPONSE_BYTES: usize = 8 * 1024 * 1024;

/// The GitHub API and the secrets for it. Lives in the shared store.
#[derive(Clone)]
pub struct Github {
    api: String,
    settings: GithubSettings,
    cipher: Option<TokenCipher>,
}

#[derive(Deserialize)]
struct Account {
    login: String,
}

#[derive(Deserialize)]
struct Commit {
    sha: String,
    tree: Object,
}

#[derive(Deserialize)]
struct Object {
    sha: String,
}

#[derive(Deserialize)]
struct Tree {
    truncated: bool,
    tree: Vec<TreeEntry>,
}

#[derive(Deserialize)]
struct TreeEntry {
    path: String,
    mode: String,
}

fn problem<T>(message: impl Into<String>) -> Result<T> {
    Err(Error::BadRequest(message.into()))
}

fn unavailable() -> Error {
    Error::BadRequest("GitHub verification is unavailable. Try again before saving.".into())
}

impl Github {
    /// # Errors
    /// When the encryption key is malformed.
    pub fn new(settings: GithubSettings) -> Result<Self> {
        Self::with_api(settings, API)
    }

    /// The same against another server, for tests.
    ///
    /// # Errors
    /// When the encryption key is malformed.
    pub fn with_api(settings: GithubSettings, api: &str) -> Result<Self> {
        let cipher = settings
            .encryption_key
            .get()
            .map(TokenCipher::from_base64)
            .transpose()?;
        Ok(Self {
            api: api.to_string(),
            settings,
            cipher,
        })
    }

    /// # Errors
    /// When the app started without it.
    pub fn from_context(ctx: &AppContext) -> Result<Self> {
        ctx.shared_store
            .get::<Self>()
            .ok_or_else(|| Error::Message("the GitHub client is missing".into()))
    }

    /// Encrypts personal tokens. Without a key nobody can save one.
    #[must_use]
    pub const fn cipher(&self) -> Option<&TokenCipher> {
        self.cipher.as_ref()
    }

    /// The name of the account `token` belongs to.
    ///
    /// # Errors
    /// `BadRequest` when GitHub refuses the token or cannot be reached.
    pub async fn login(&self, token: &str) -> Result<String> {
        let account: Account = self.get(&self.client()?, "/user", Some(token)).await?;
        Ok(account.login)
    }

    /// Checks that the commit exists and holds everything `setup` names.
    ///
    /// A personal token is used alone: if GitHub rejects it, the server's own
    /// token is never tried instead. Without one, the server's token serves only
    /// the repositories listed for this class.
    ///
    /// # Errors
    /// `BadRequest` when something is missing or GitHub cannot be reached.
    pub async fn verify(
        &self,
        class_pid: Uuid,
        setup: &RepositorySetup,
        personal: Option<&str>,
    ) -> Result<()> {
        let token = match personal {
            Some(token) => Some(token),
            None => self.server_token(class_pid, &setup.github_repository)?,
        };
        let client = self.client()?;
        let base = format!("/repos/{}/git", setup.github_repository);
        let commit: Commit = self
            .get(
                &client,
                &format!("{base}/commits/{}", setup.commit_sha),
                token,
            )
            .await?;
        let tree = &commit.tree.sha;
        if commit.sha != setup.commit_sha
            || tree.len() != 40
            || !tree.bytes().all(|b| b.is_ascii_hexdigit())
        {
            return problem("GitHub returned an unexpected commit or tree.");
        }
        let tree: Tree = self
            .get(&client, &format!("{base}/trees/{tree}?recursive=1"), token)
            .await?;
        verify_paths(setup, &tree)
    }

    fn server_token(&self, class_pid: Uuid, repository: &str) -> Result<Option<&str>> {
        if !self.settings.class_may_use(class_pid, repository) {
            return Ok(None);
        }
        self.settings.token.get().map_or_else(
            || problem("GitHub authentication is missing for this class repository."),
            |token| Ok(Some(token)),
        )
    }

    fn client(&self) -> Result<Client> {
        // A redirect could carry the request somewhere else, so none is followed.
        Client::builder()
            .https_only(self.api.starts_with("https://"))
            .redirect(Policy::none())
            .user_agent("Grade-O-Matic")
            .timeout(Duration::from_secs(8))
            .build()
            .map_err(Error::wrap)
    }

    async fn get<T: DeserializeOwned>(
        &self,
        client: &Client,
        path: &str,
        token: Option<&str>,
    ) -> Result<T> {
        let mut request = client
            .get(format!("{}{path}", self.api))
            .header("Accept", "application/vnd.github+json")
            .header("X-GitHub-Api-Version", "2022-11-28");
        if let Some(token) = token {
            request = request.bearer_auth(token);
        }
        let mut response = request.send().await.map_err(|_| unavailable())?;
        match response.status() {
            StatusCode::OK => {}
            StatusCode::NOT_FOUND => {
                return problem(
                    "GitHub could not find this repository or commit with the configured access. \
                     Check the SHA and private repository access.",
                );
            }
            StatusCode::UNAUTHORIZED => {
                return problem(
                    "GitHub rejected the token. Check whether it expired or was revoked.",
                );
            }
            StatusCode::FORBIDDEN | StatusCode::TOO_MANY_REQUESTS => {
                return problem(
                    "GitHub denied or rate-limited verification. \
                     Check repository access or try again later.",
                );
            }
            status if status.is_redirection() => {
                return problem(
                    "GitHub redirected this request. \
                     Enter the repository's current owner and name.",
                );
            }
            _ => return Err(unavailable()),
        }
        let mut body = Vec::new();
        while let Some(chunk) = response.chunk().await.map_err(|_| unavailable())? {
            if body.len() + chunk.len() > MAX_RESPONSE_BYTES {
                return problem("The GitHub tree exceeded the verification size limit.");
            }
            body.extend_from_slice(&chunk);
        }
        serde_json::from_slice(&body).map_err(|_| unavailable())
    }
}

/// Git's modes for a regular file, plain or executable. A symlink is neither.
const FILE: [&str; 2] = ["100644", "100755"];
const DIRECTORY: &str = "040000";

fn verify_paths(setup: &RepositorySetup, tree: &Tree) -> Result<()> {
    if tree.truncated {
        return problem(
            "GitHub returned an incomplete tree. This repository is too large to verify.",
        );
    }
    let modes: HashMap<_, _> = tree
        .tree
        .iter()
        .map(|entry| (entry.path.as_str(), entry.mode.as_str()))
        .collect();
    let is_file = |path: &str| modes.get(path).is_some_and(|mode| FILE.contains(mode));
    let is_directory = |path: &str| modes.get(path) == Some(&DIRECTORY);

    let target = &setup.test_target;
    if !is_file(target) && !is_directory(target) {
        return problem(format!(
            "Test target '{target}' is not a regular file or directory at this commit."
        ));
    }
    for mapping in &setup.file_mappings {
        let path = &mapping.destination;
        let (found, expected) = if mapping.directory {
            (is_directory(path), "directory")
        } else {
            (is_file(path), "regular file")
        };
        if !found {
            return problem(format!(
                "Mapping destination '{path}' must be a {expected} at this commit."
            ));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::assignment_repository_setups::SetupForm;

    #[test]
    fn verifies_exact_paths_and_rejects_symlinks_and_partial_trees() {
        let setup = SetupForm {
            github_repository: "cs/course".into(),
            commit_sha: "ab".repeat(20),
            docker_image: String::new(),
            test_target: "tests/check.csproj".into(),
            file_mappings: "answers/ -> src/\nBank.cs -> starter/Bank.cs".into(),
        }
        .parse()
        .unwrap();
        let tree = |truncated, entries: [(&str, &str); 3]| Tree {
            truncated,
            tree: entries
                .map(|(path, mode)| TreeEntry {
                    path: path.into(),
                    mode: mode.into(),
                })
                .into(),
        };
        let target = ("tests/check.csproj", "100644");
        let (src, bank) = (("src", "040000"), ("starter/Bank.cs", "100755"));
        assert!(verify_paths(&setup, &tree(false, [target, src, bank])).is_ok());
        assert!(verify_paths(&setup, &tree(true, [target, src, bank])).is_err());
        for broken in [
            [target, src, ("starter/Bank.cs", "120000")],
            [target, src, ("starter/bank.cs", "100644")],
            [target, ("src", "100644"), bank],
            [("tests/check.csproj", "120000"), src, bank],
        ] {
            assert!(verify_paths(&setup, &tree(false, broken)).is_err());
        }
    }
}
