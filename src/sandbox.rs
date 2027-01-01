//! Runs untrusted Python in a throwaway Docker container.
use std::{collections::BTreeMap, process::Stdio, time::Duration};

use loco_rs::{Error, Result};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    process::Command,
    time::timeout,
};
use uuid::Uuid;

const CASE_TIMEOUT: Duration = Duration::from_secs(10);
const MAX_OUTPUT_BYTES: u64 = 16 * 1024;

// Only source files and this case's input enter the container. The expected
// output stays on the worker.
const PYTHON_BOOTSTRAP: &str = r#"
import json
import os
import subprocess
import sys
from pathlib import Path

files, entrypoint, stdin = json.load(sys.stdin)
os.chdir("/work")
for name, source in files.items():
    Path(name).write_text(source, encoding="utf-8")
with open(".stdin", "w+", encoding="utf-8") as input_file:
    input_file.write(stdin)
    input_file.seek(0)
    os.unlink(".stdin")
    result = subprocess.run([sys.executable, "-E", "-s", "-B", entrypoint], stdin=input_file)
sys.exit(0 if result.returncode == 0 else 1)
"#;

/// An approved Python image, pinned by digest so it cannot change unnoticed.
#[derive(Debug, Clone)]
pub struct Sandbox {
    image: String,
}

/// One program run: which job and case it belongs to, and what goes in.
pub struct Run<'a> {
    pub job: Uuid,
    pub case: usize,
    pub files: &'a BTreeMap<String, String>,
    pub entrypoint: &'a str,
    pub stdin: &'a str,
}

impl Run<'_> {
    fn container(&self) -> String {
        container_name(self.job, self.case)
    }
}

fn container_name(job: Uuid, case: usize) -> String {
    format!("grade-o-matic-{job}-{case}")
}

fn failed(message: &str) -> Error {
    Error::Message(message.to_string())
}

impl Sandbox {
    /// # Errors
    /// When `image` is not pinned by a SHA-256 digest.
    pub fn new(image: &str) -> Result<Self> {
        let pinned = image
            .rsplit_once("@sha256:")
            .is_some_and(|(repository, digest)| {
                !repository.is_empty()
                    && !repository.starts_with('-')
                    && digest.len() == 64
                    && digest.bytes().all(|byte| byte.is_ascii_hexdigit())
            });
        if pinned {
            Ok(Self {
                image: image.to_string(),
            })
        } else {
            Err(failed("the grading image must be pinned: name@sha256:…"))
        }
    }

    /// Removes the container of a case, if an interrupted attempt left one.
    ///
    /// # Errors
    /// When it may still be there.
    pub async fn remove(job: Uuid, case: usize) -> Result<()> {
        let name = container_name(job, case);
        let removed = timeout(
            CASE_TIMEOUT,
            Command::new("docker")
                .args(["rm", "-f", &name])
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .kill_on_drop(true)
                .status(),
        )
        .await;
        if matches!(removed, Ok(Ok(status)) if status.success()) {
            return Ok(());
        }
        // A failed remove can mean the container already exited. Confirm it is gone.
        let listed = timeout(
            CASE_TIMEOUT,
            Command::new("docker")
                .args(["container", "ls", "-aq", "--filter"])
                .arg(format!("name=^/{name}$"))
                .kill_on_drop(true)
                .output(),
        )
        .await;
        if matches!(listed, Ok(Ok(output)) if output.status.success() && output.stdout.is_empty()) {
            Ok(())
        } else {
            Err(failed("could not confirm grading container cleanup"))
        }
    }

    /// Whether the program exits cleanly and prints exactly `expected`. Running
    /// too long or printing too much counts as a wrong answer.
    ///
    /// # Errors
    /// When Docker could not run it, which says nothing about the program.
    pub async fn passes(&self, run: &Run<'_>, expected: &str) -> Result<bool> {
        let payload = serde_json::to_vec(&(run.files, run.entrypoint, run.stdin))?;
        let mut child = Command::new("docker")
            .args(["run", "--rm", "--name", &run.container()])
            .args([
                "--pull=never",
                "--network=none",
                "--read-only",
                "--cap-drop=ALL",
                "--security-opt=no-new-privileges",
                "--user=65534:65534",
                "--pids-limit=32",
                "--cpus=1",
                "--memory=128m",
                "--memory-swap=128m",
                "--ulimit",
                "nofile=64:64",
                "--log-driver=none",
                "--tmpfs",
                "/work:rw,noexec,nosuid,nodev,size=16m,mode=1777",
                "--workdir=/work",
                "--interactive",
                "--entrypoint=python3",
                &self.image,
                "-I",
                "-B",
                "-c",
                PYTHON_BOOTSTRAP,
            ])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .spawn()?;
        let mut input = child
            .stdin
            .take()
            .ok_or_else(|| failed("no container stdin"))?;
        let mut output = child
            .stdout
            .take()
            .ok_or_else(|| failed("no container stdout"))?
            .take(MAX_OUTPUT_BYTES + 1);

        let finished = timeout(CASE_TIMEOUT, async {
            let write = async {
                // An early process exit is classified using its exit status below.
                let _ = input.write_all(&payload).await;
                drop(input);
            };
            let mut bytes = Vec::new();
            let ((), read) = tokio::join!(write, output.read_to_end(&mut bytes));
            read?;
            if bytes.len() as u64 > MAX_OUTPUT_BYTES {
                return Ok(None);
            }
            Ok::<_, std::io::Error>(Some((child.wait().await?, bytes)))
        })
        .await;

        match finished {
            Ok(Ok(Some((status, bytes)))) => {
                // The bootstrap itself exits with 0 or 1, so these are Docker's.
                if matches!(status.code(), Some(125..=127) | None) {
                    return Err(Error::Message(format!(
                        "Docker could not run the grading case: {status}"
                    )));
                }
                Ok(status.success() && bytes == expected.as_bytes())
            }
            other => {
                let _ = child.kill().await;
                Self::remove(run.job, run.case).await?;
                match other {
                    Ok(Err(err)) => Err(err.into()),
                    _ => Ok(false),
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_image_must_be_pinned() {
        let digest = "ab".repeat(32);
        assert!(Sandbox::new(&format!("python@sha256:{digest}")).is_ok());
        for image in [
            "python:3.13".to_string(),
            "python@sha256:abc".to_string(),
            format!("@sha256:{digest}"),
            format!("--privileged@sha256:{digest}"),
        ] {
            assert!(Sandbox::new(&image).is_err(), "{image}");
        }
    }
}
