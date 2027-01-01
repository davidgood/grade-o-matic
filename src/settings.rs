//! The app's own settings: the `settings:` block in `config/<env>.yaml`.
use std::{collections::HashMap, fmt};

use loco_rs::{Result, app::AppContext};
use serde::Deserialize;
use uuid::Uuid;

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Settings {
    pub uploads: Uploads,
    pub github: GithubSettings,
    pub grading: Grading,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Grading {
    /// The approved Python image, pinned by digest. Only the worker needs it.
    pub sandbox_image: Option<String>,
}

/// Secrets for checking private repositories. Only the web server needs them;
/// a grading worker runs without.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct GithubSettings {
    /// 32 bytes as base64. Without it instructors cannot save a token.
    pub encryption_key: Secret,
    /// The server's own token, for the repositories below.
    pub token: Secret,
    /// Class `pid` to the `owner/repository` names it may check with `token`.
    pub class_repositories: Option<HashMap<Uuid, Vec<String>>>,
}

impl GithubSettings {
    #[must_use]
    pub fn class_may_use(&self, class_pid: Uuid, repository: &str) -> bool {
        self.class_repositories
            .as_ref()
            .and_then(|classes| classes.get(&class_pid))
            .is_some_and(|allowed| {
                allowed
                    .iter()
                    .any(|name| name.eq_ignore_ascii_case(repository))
            })
    }
}

/// A setting that stays hidden when this struct is printed.
#[derive(Clone, Default, Deserialize)]
pub struct Secret(String);

impl Secret {
    /// The value, or `None` when it was left empty.
    #[must_use]
    pub fn get(&self) -> Option<&str> {
        let value = self.0.trim();
        (!value.is_empty()).then_some(value)
    }
}

impl From<&str> for Secret {
    fn from(value: &str) -> Self {
        Self(value.to_string())
    }
}

impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(if self.get().is_some() {
            "[hidden]"
        } else {
            "[empty]"
        })
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Uploads {
    /// The most one request may hold, all files together.
    pub max_bytes: usize,
    /// File name endings people may upload, without the dot.
    pub allowed_extensions: Vec<String>,
}

impl Default for Uploads {
    fn default() -> Self {
        let documents = "jpg jpeg png gif webp svg pdf doc docx ppt pptx xls xlsx hwp hwpx txt zip";
        let code = "py ipynb js ts java cs csproj c h cc cpp hpp rs go sql html css \
                    md csv json toml xml yaml yml";
        Self {
            max_bytes: 50 * 1024 * 1024,
            allowed_extensions: documents
                .split_whitespace()
                .chain(code.split_whitespace())
                .map(ToString::to_string)
                .collect(),
        }
    }
}

impl Settings {
    /// # Errors
    /// When `settings:` does not match these fields.
    pub fn from_context(ctx: &AppContext) -> Result<Self> {
        ctx.config.settings::<Self>()
    }
}

impl Uploads {
    #[must_use]
    pub fn allows(&self, file_name: &str) -> bool {
        file_name.rsplit_once('.').is_some_and(|(_, extension)| {
            self.allowed_extensions
                .iter()
                .any(|allowed| allowed.eq_ignore_ascii_case(extension))
        })
    }
}
