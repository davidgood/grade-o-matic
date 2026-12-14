pub mod instructor_setup;

pub mod sandbox;

use crate::{common::error::AppError, domains::file::FileDto};
use std::collections::HashSet;

use serde::{Deserialize, Serialize};

pub const MAX_SOURCE_BYTES: u64 = 512 * 1024;

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct PythonSuite {
    pub entrypoint: String,
    pub cases: Vec<PythonCase>,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct PythonCase {
    pub stdin: String,
    pub stdout: String,
}

impl PythonSuite {
    pub fn validate_files(&self, files: &[FileDto]) -> Result<(), AppError> {
        let names = files
            .iter()
            .map(|file| file.original_filename.as_str())
            .collect::<HashSet<_>>();
        if !names.contains(self.entrypoint.as_str())
            || names.len() != files.len()
            || files.len() > 16
            || files.iter().any(|file| {
                !valid_python_filename(&file.original_filename)
                    || file.data.is_empty()
                    || file.data.len() as u64 > MAX_SOURCE_BYTES
                    || std::str::from_utf8(&file.data).is_err()
            })
        {
            return Err(AppError::ValidationError(format!(
                "Submit up to 16 uniquely named UTF-8 Python files, including {}, with each file no larger than 512 KiB.",
                self.entrypoint
            )));
        }
        Ok(())
    }

    pub fn validate(&self) -> bool {
        valid_python_filename(&self.entrypoint)
            && (1..=10).contains(&self.cases.len())
            && self
                .cases
                .iter()
                .all(|case| case.stdin.len() <= 4096 && case.stdout.len() <= 4096)
    }
}

pub fn valid_python_filename(name: &str) -> bool {
    name.strip_suffix(".py").is_some_and(|stem| {
        !stem.is_empty()
            && stem.len() <= 100
            && stem
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
    })
}

#[derive(Debug, Serialize, sqlx::FromRow)]
pub struct GradingResult {
    pub submitted_at: chrono::DateTime<chrono::Utc>,
    pub status: String,
    pub result_summary: Option<String>,
    pub filenames: Vec<String>,
}

#[derive(sqlx::FromRow)]
pub struct GradingConfig {
    pub suite: sqlx::types::Json<PythonSuite>,
    pub enabled: bool,
}
