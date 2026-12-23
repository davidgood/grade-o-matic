use anyhow::{Context, Result, bail, ensure};
use std::{collections::BTreeMap, process::Stdio, time::Duration};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    process::Command,
    time::timeout,
};
use uuid::Uuid;

const CASE_TIMEOUT: Duration = Duration::from_secs(10);
const MAX_OUTPUT_BYTES: u64 = 16 * 1024;

// Only source files and this case's input enter the container. Expected output stays on the worker.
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

pub struct DockerSandboxRunner {
    image: String,
}

impl DockerSandboxRunner {
    pub fn new(image: String) -> Result<Self> {
        let (repository, digest) = image
            .rsplit_once("@sha256:")
            .context("grading image requires a SHA-256 digest")?;
        ensure!(
            !repository.is_empty()
                && !repository.starts_with('-')
                && digest.len() == 64
                && digest.bytes().all(|byte| byte.is_ascii_hexdigit()),
            "invalid grading image reference"
        );
        Ok(Self { image })
    }

    pub async fn remove_case(job_id: Uuid, case_index: usize) -> Result<()> {
        let name = format!("grade-o-matic-{job_id}-{case_index}");
        let cleanup = timeout(
            CASE_TIMEOUT,
            Command::new("docker")
                .args(["rm", "-f", &name])
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .kill_on_drop(true)
                .status(),
        )
        .await;
        if matches!(cleanup, Ok(Ok(status)) if status.success()) {
            return Ok(());
        }
        // A failed remove can mean the container already exited. Confirm it is gone.
        let inspect = timeout(
            CASE_TIMEOUT,
            Command::new("docker")
                .args([
                    "container",
                    "ls",
                    "-aq",
                    "--filter",
                    &format!("name=^/{name}$"),
                ])
                .kill_on_drop(true)
                .output(),
        )
        .await;
        ensure!(
            matches!(inspect, Ok(Ok(output)) if output.status.success() && output.stdout.is_empty()),
            "could not confirm grading container cleanup"
        );
        Ok(())
    }

    pub async fn run_case(
        &self,
        job_id: Uuid,
        case_index: usize,
        files: &BTreeMap<String, String>,
        entrypoint: &str,
        stdin: &str,
        expected: &str,
    ) -> Result<bool> {
        let name = format!("grade-o-matic-{job_id}-{case_index}");
        let payload = serde_json::to_vec(&(files, entrypoint, stdin))?;
        let mut command = Command::new("docker");
        command
            .args([
                "run",
                "--rm",
                "--name",
                &name,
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
            .kill_on_drop(true);

        let mut child = command.spawn().context("starting Docker")?;
        let mut input = child.stdin.take().context("opening container stdin")?;
        let mut output = child
            .stdout
            .take()
            .context("opening container stdout")?
            .take(MAX_OUTPUT_BYTES + 1);
        let result = timeout(CASE_TIMEOUT, async {
            let write = async {
                // An early process exit is classified using its exit status below.
                let _ = input.write_all(&payload).await;
                drop(input);
            };
            let read = async {
                let mut bytes = Vec::new();
                output.read_to_end(&mut bytes).await?;
                Ok::<_, std::io::Error>(bytes)
            };
            let (_, bytes) = tokio::join!(write, read);
            let bytes = bytes?;
            if bytes.len() as u64 > MAX_OUTPUT_BYTES {
                return Ok::<_, anyhow::Error>(None);
            }
            let status = child.wait().await?;
            Ok(Some((status, bytes)))
        })
        .await;
        match result {
            Ok(Ok(Some((status, bytes)))) => {
                if matches!(status.code(), Some(125..=127) | None) {
                    bail!("Docker could not run the grading case: {status}");
                }
                Ok(status.success() && bytes == expected.as_bytes())
            }
            other => {
                let _ = child.kill().await;
                Self::remove_case(job_id, case_index).await?;
                match other {
                    Ok(Err(error)) => Err(error),
                    _ => Ok(false),
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    #[ignore = "requires Docker and an approved local Python image in GRADER_SANDBOX_IMAGE"]
    async fn grades_python_sources_in_docker() {
        let runner =
            DockerSandboxRunner::new(std::env::var("GRADER_SANDBOX_IMAGE").unwrap()).unwrap();
        let files = BTreeMap::from([
            (
                "main.py".to_string(),
                "from helper import square\nprint(square(int(input())))\n".to_string(),
            ),
            (
                "helper.py".to_string(),
                "def square(value):\n    return value * value\n".to_string(),
            ),
        ]);
        assert!(
            runner
                .run_case(Uuid::new_v4(), 0, &files, "main.py", "3\n", "9\n")
                .await
                .unwrap()
        );
        assert!(
            !runner
                .run_case(Uuid::new_v4(), 0, &files, "main.py", "3\n", "10\n")
                .await
                .unwrap()
        );
        let files = BTreeMap::from([("main.py".to_string(), "while True: pass\n".to_string())]);
        assert!(
            !runner
                .run_case(Uuid::new_v4(), 0, &files, "main.py", "", "")
                .await
                .unwrap()
        );
        let files =
            BTreeMap::from([("main.py".to_string(), "raise SystemExit(125)\n".to_string())]);
        assert!(
            !runner
                .run_case(Uuid::new_v4(), 0, &files, "main.py", "", "")
                .await
                .unwrap()
        );
    }
}
