//! Starting the helper process and exchanging lines with it.
//!
//! The two traits exist so that the engine's decisions (retry without the
//! GPU, restart after a crash) are tested without a real process or model.

use std::path::PathBuf;
use std::process::Stdio;
use std::time::Duration;

use async_trait::async_trait;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, ChildStdout, Command};

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum LinkError {
    #[error("the speech helper could not be started: {0}")]
    Launch(String),
    #[error("the speech helper stopped unexpectedly")]
    Closed,
    #[error("the speech helper did not answer within {0} seconds")]
    Timeout(u64),
    #[error("could not talk to the speech helper: {0}")]
    Io(String),
}

/// A running helper.
#[async_trait]
pub trait HelperLink: Send {
    /// Sends one request line and waits for the answer line.
    async fn exchange(&mut self, line: &str, timeout: Duration) -> Result<String, LinkError>;

    /// Ends the helper: a polite request first, then by force.
    async fn close(&mut self);
}

/// Starts helpers.
#[async_trait]
pub trait HelperLauncher: Send + Sync {
    async fn launch(&self) -> Result<Box<dyn HelperLink>, LinkError>;
}

/// How long a helper gets to leave on its own before it is stopped.
const SHUTDOWN_GRACE: Duration = Duration::from_secs(3);

/// The helper only looks at its idle timer between requests, and this engine
/// stops it after every job, so the timer just has to be out of the way.
const HELPER_IDLE_TIMEOUT_SECS: &str = "86400";

/// Starts the real `llama-helper` binary.
pub struct ProcessLauncher {
    binary: PathBuf,
}

impl ProcessLauncher {
    pub fn new(binary: PathBuf) -> Self {
        Self { binary }
    }
}

#[async_trait]
impl HelperLauncher for ProcessLauncher {
    async fn launch(&self) -> Result<Box<dyn HelperLink>, LinkError> {
        let mut command = Command::new(&self.binary);
        command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            // The helper's log lines join the app's own output.
            .stderr(Stdio::inherit())
            .env("LLAMA_IDLE_TIMEOUT", HELPER_IDLE_TIMEOUT_SECS)
            // The helper must never outlive the app.
            .kill_on_drop(true);

        #[cfg(target_os = "windows")]
        {
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            command.creation_flags(CREATE_NO_WINDOW);
        }

        let mut child = command
            .spawn()
            .map_err(|error| LinkError::Launch(format!("{}: {error}", self.binary.display())))?;
        let stdin = child
            .stdin
            .take()
            .ok_or_else(|| LinkError::Launch("no input pipe".into()))?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| LinkError::Launch("no output pipe".into()))?;
        log::info!(
            "Qwen3-ASR: started the speech helper {}",
            self.binary.display()
        );
        Ok(Box::new(ProcessLink {
            child,
            stdin: Some(stdin),
            stdout: BufReader::new(stdout),
        }))
    }
}

/// A helper process and its pipes.
pub struct ProcessLink {
    child: Child,
    stdin: Option<ChildStdin>,
    stdout: BufReader<ChildStdout>,
}

impl ProcessLink {
    async fn send(&mut self, line: &str) -> Result<(), LinkError> {
        let stdin = self.stdin.as_mut().ok_or(LinkError::Closed)?;
        let mut bytes = Vec::with_capacity(line.len() + 1);
        bytes.extend_from_slice(line.as_bytes());
        bytes.push(b'\n');
        stdin.write_all(&bytes).await.map_err(broken_pipe)?;
        stdin.flush().await.map_err(broken_pipe)
    }

    /// The next line that looks like an answer. Anything else a library
    /// might print to standard output is skipped.
    async fn receive(&mut self) -> Result<String, LinkError> {
        let mut line = String::new();
        loop {
            line.clear();
            let read = self
                .stdout
                .read_line(&mut line)
                .await
                .map_err(|error| LinkError::Io(error.to_string()))?;
            if read == 0 {
                return Err(LinkError::Closed);
            }
            if line.trim_start().starts_with('{') {
                return Ok(line.trim().to_string());
            }
        }
    }
}

/// Writing to a helper that is gone is the same news as reading its end.
fn broken_pipe(error: std::io::Error) -> LinkError {
    match error.kind() {
        std::io::ErrorKind::BrokenPipe | std::io::ErrorKind::ConnectionReset => LinkError::Closed,
        _ => LinkError::Io(error.to_string()),
    }
}

#[async_trait]
impl HelperLink for ProcessLink {
    async fn exchange(&mut self, line: &str, timeout: Duration) -> Result<String, LinkError> {
        self.send(line).await?;
        match tokio::time::timeout(timeout, self.receive()).await {
            Ok(answer) => answer,
            Err(_) => {
                // A helper that is still busy would answer the wrong request later.
                let _ = self.child.start_kill();
                Err(LinkError::Timeout(timeout.as_secs()))
            }
        }
    }

    async fn close(&mut self) {
        let _ = self.send(r#"{"type":"shutdown"}"#).await;
        // Closing its input ends a helper that missed the request.
        self.stdin = None;
        if tokio::time::timeout(SHUTDOWN_GRACE, self.child.wait())
            .await
            .is_err()
        {
            let _ = self.child.kill().await;
        }
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    /// A stand-in helper: a shell script that answers each line it reads.
    fn script(dir: &std::path::Path, body: &str) -> PathBuf {
        let path = dir.join("fake-helper.sh");
        std::fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        path
    }

    #[tokio::test]
    async fn exchanges_lines_and_skips_noise_on_standard_output() {
        let dir = tempfile::tempdir().unwrap();
        let helper = script(
            dir.path(),
            r#"while read line; do echo "loading..."; echo ""; echo "{\"echo\":$line}"; done"#,
        );
        let mut link = ProcessLauncher::new(helper).launch().await.unwrap();
        let answer = link
            .exchange(r#"{"n":1}"#, Duration::from_secs(5))
            .await
            .unwrap();
        assert_eq!(answer, r#"{"echo":{"n":1}}"#);
        let answer = link
            .exchange(r#"{"n":2}"#, Duration::from_secs(5))
            .await
            .unwrap();
        assert_eq!(answer, r#"{"echo":{"n":2}}"#);
        link.close().await;
    }

    #[tokio::test]
    async fn a_helper_that_dies_is_reported_as_closed() {
        let dir = tempfile::tempdir().unwrap();
        let helper = script(dir.path(), "read line; exit 3");
        let mut link = ProcessLauncher::new(helper).launch().await.unwrap();
        let error = link
            .exchange("{}", Duration::from_secs(5))
            .await
            .unwrap_err();
        assert_eq!(error, LinkError::Closed);
        // Talking to it again gives the same news, not a hang.
        let error = link
            .exchange("{}", Duration::from_secs(5))
            .await
            .unwrap_err();
        assert_eq!(error, LinkError::Closed);
        link.close().await;
    }

    #[tokio::test]
    async fn a_silent_helper_times_out_and_is_stopped() {
        let dir = tempfile::tempdir().unwrap();
        let helper = script(dir.path(), "read line; exec sleep 600");
        let mut link = ProcessLauncher::new(helper).launch().await.unwrap();
        let started = std::time::Instant::now();
        let error = link
            .exchange("{}", Duration::from_millis(200))
            .await
            .unwrap_err();
        assert_eq!(error, LinkError::Timeout(0));
        link.close().await;
        assert!(
            started.elapsed() < Duration::from_secs(10),
            "close must not wait for the sleep"
        );
    }

    #[tokio::test]
    async fn close_asks_the_helper_to_leave() {
        let dir = tempfile::tempdir().unwrap();
        let marker = dir.path().join("asked");
        let helper = script(
            dir.path(),
            &format!(
                r#"while read line; do case "$line" in *shutdown*) echo asked > "{}"; exit 0;; esac; done"#,
                marker.display()
            ),
        );
        let mut link = ProcessLauncher::new(helper).launch().await.unwrap();
        link.close().await;
        assert_eq!(std::fs::read_to_string(&marker).unwrap().trim(), "asked");
    }

    #[tokio::test]
    async fn a_missing_binary_is_a_launch_error() {
        let launcher = ProcessLauncher::new(PathBuf::from("/no/such/helper"));
        let Err(error) = launcher.launch().await else {
            panic!("launch should fail");
        };
        assert!(matches!(error, LinkError::Launch(_)), "{error:?}");
    }
}
