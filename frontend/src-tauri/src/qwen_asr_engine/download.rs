//! Download of one model file: resumable, cancellable and verified.
//!
//! The bytes go to `<name>.part`. An interrupted download continues from the
//! end of that file. Only a file with the expected size and SHA-256 gets its
//! final name, so nothing half-downloaded or altered is ever loaded.

use std::path::Path;
use std::time::{Duration, Instant};

use futures_util::StreamExt;
use reqwest::header::{CONTENT_RANGE, RANGE};
use reqwest::StatusCode;
use sha2::{Digest, Sha256};
use tokio::fs::{self, OpenOptions};
use tokio::io::AsyncWriteExt;
use tokio_util::sync::CancellationToken;

use super::catalog::{ModelFile, ModelSpec};
use super::store::{file_state, part_path, FileState};

/// A download that delivers nothing for this long is given up; what arrived
/// stays on disk and the next attempt continues from there.
const STALL_TIMEOUT: Duration = Duration::from_secs(60);

/// Shortest time between two progress reports.
const REPORT_INTERVAL: Duration = Duration::from_millis(250);

#[derive(Debug, thiserror::Error)]
pub enum DownloadError {
    #[error("the download was cancelled")]
    Cancelled,
    #[error("the server answered {status} for {filename}")]
    Status { filename: String, status: u16 },
    #[error("the connection failed while downloading {filename}: {message}")]
    Network { filename: String, message: String },
    #[error("{filename} ended after {received} of {expected} bytes; start the download again to continue")]
    Incomplete {
        filename: String,
        received: u64,
        expected: u64,
    },
    #[error("the server sent more data for {filename} than the {expected} bytes expected")]
    TooLong { filename: String, expected: u64 },
    #[error("{filename} does not match its expected checksum and was removed; download it again")]
    Checksum { filename: String },
    #[error("could not write {filename}: {message}")]
    Disk { filename: String, message: String },
}

impl DownloadError {
    fn disk(file: &ModelFile, error: std::io::Error) -> Self {
        DownloadError::Disk {
            filename: file.filename.to_string(),
            message: error.to_string(),
        }
    }

    fn network(file: &ModelFile, error: reqwest::Error) -> Self {
        DownloadError::Network {
            filename: file.filename.to_string(),
            // The address is left out: it is long and of no use to the reader.
            message: error.without_url().to_string(),
        }
    }
}

/// Makes sure every file of `spec` is in `model_dir`.
///
/// `url_of` names the address of a file. `on_progress` gets the bytes of the
/// whole model that are on disk.
pub async fn fetch_model(
    client: &reqwest::Client,
    spec: &ModelSpec,
    model_dir: &Path,
    url_of: &(dyn Fn(&ModelFile) -> String + Sync),
    cancel: &CancellationToken,
    on_progress: &mut (dyn FnMut(u64) + Send),
) -> Result<(), DownloadError> {
    let files = spec.files();
    // What later files already have on disk counts from the start, so a
    // resumed download does not appear to begin again.
    let on_disk: Vec<u64> = files
        .iter()
        .map(|file| match file_state(model_dir, file) {
            FileState::Complete => file.bytes,
            FileState::Incomplete { downloaded } => downloaded,
            FileState::WrongSize { .. } => 0,
        })
        .collect();

    let mut finished = 0u64;
    for (index, file) in files.iter().enumerate() {
        let waiting: u64 = on_disk[index + 1..].iter().sum();
        let dest = model_dir.join(file.filename);
        let mut report = |bytes: u64| on_progress(finished + bytes + waiting);
        fetch_file(client, &url_of(file), &dest, file, cancel, &mut report).await?;
        finished += file.bytes;
    }
    Ok(())
}

/// A progress report for the person waiting.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Progress {
    pub downloaded_bytes: u64,
    pub total_bytes: u64,
    /// Megabytes a second since the report before.
    pub speed_mbps: f64,
}

impl Progress {
    /// Whole percent, 100 only when everything is there.
    pub fn percent(&self) -> u8 {
        if self.total_bytes == 0 {
            return 0;
        }
        (self.downloaded_bytes.min(self.total_bytes) as u128 * 100 / self.total_bytes as u128) as u8
    }
}

/// Turns the stream of byte counts into a few reports a second.
pub struct ProgressMeter {
    total_bytes: u64,
    last: Option<(Instant, u64)>,
}

impl ProgressMeter {
    pub fn new(total_bytes: u64) -> Self {
        Self {
            total_bytes,
            last: None,
        }
    }

    /// A report, if one is due: the first count, the last one, and otherwise
    /// one every [`REPORT_INTERVAL`].
    pub fn update(&mut self, now: Instant, downloaded_bytes: u64) -> Option<Progress> {
        let speed_mbps = match self.last {
            None => 0.0,
            Some((then, before)) => {
                let elapsed = now.saturating_duration_since(then);
                if elapsed < REPORT_INTERVAL && downloaded_bytes < self.total_bytes {
                    return None;
                }
                let megabytes = downloaded_bytes.saturating_sub(before) as f64 / (1024.0 * 1024.0);
                if elapsed.is_zero() {
                    0.0
                } else {
                    megabytes / elapsed.as_secs_f64()
                }
            }
        };
        self.last = Some((now, downloaded_bytes));
        Some(Progress {
            downloaded_bytes,
            total_bytes: self.total_bytes,
            speed_mbps,
        })
    }
}

/// Makes sure `dest` holds `file`, downloading what is missing from `url`.
///
/// `on_progress` is called with the bytes of this file that are on disk: once
/// at the start (so a resumed download does not begin at zero) and after
/// every chunk written.
pub async fn fetch_file(
    client: &reqwest::Client,
    url: &str,
    dest: &Path,
    file: &ModelFile,
    cancel: &CancellationToken,
    on_progress: &mut (dyn FnMut(u64) + Send),
) -> Result<(), DownloadError> {
    let disk = |error| DownloadError::disk(file, error);

    if existing_len(dest).await == Some(file.bytes) {
        on_progress(file.bytes);
        return Ok(());
    }
    // A file under the final name with another size is not ours to resume.
    remove_if_present(dest).await.map_err(disk)?;

    let part = part_path(dest);
    let mut have = existing_len(&part).await.unwrap_or(0);
    if have > file.bytes {
        remove_if_present(&part).await.map_err(disk)?;
        have = 0;
    }
    on_progress(have);

    if have < file.bytes {
        have = receive(client, url, &part, file, have, cancel, on_progress).await?;
    }
    if have != file.bytes {
        return Err(DownloadError::Incomplete {
            filename: file.filename.to_string(),
            received: have,
            expected: file.bytes,
        });
    }

    if cancel.is_cancelled() {
        return Err(DownloadError::Cancelled);
    }
    if sha256_of(&part).await.map_err(disk)? != file.sha256 {
        remove_if_present(&part).await.map_err(disk)?;
        return Err(DownloadError::Checksum {
            filename: file.filename.to_string(),
        });
    }
    fs::rename(&part, dest).await.map_err(disk)
}

/// Appends the rest of the file to `part`. Returns the bytes on disk after.
async fn receive(
    client: &reqwest::Client,
    url: &str,
    part: &Path,
    file: &ModelFile,
    mut have: u64,
    cancel: &CancellationToken,
    on_progress: &mut (dyn FnMut(u64) + Send),
) -> Result<u64, DownloadError> {
    let disk = |error| DownloadError::disk(file, error);
    let network = |error| DownloadError::network(file, error);

    let mut request = client.get(url);
    if have > 0 {
        request = request.header(RANGE, format!("bytes={have}-"));
    }
    let response = tokio::select! {
        biased;
        _ = cancel.cancelled() => return Err(DownloadError::Cancelled),
        response = request.send() => response.map_err(network)?,
    };

    let resumed = match response.status() {
        StatusCode::PARTIAL_CONTENT if have > 0 && range_starts_at(&response, have) => true,
        // The server ignored the range and sends the whole file again.
        StatusCode::OK => false,
        status => {
            return Err(DownloadError::Status {
                filename: file.filename.to_string(),
                status: status.as_u16(),
            })
        }
    };
    if !resumed {
        have = 0;
        on_progress(0);
    }

    if let Some(parent) = part.parent() {
        fs::create_dir_all(parent).await.map_err(disk)?;
    }
    let mut output = OpenOptions::new()
        .create(true)
        .write(true)
        .append(resumed)
        .truncate(!resumed)
        .open(part)
        .await
        .map_err(disk)?;

    let mut stream = response.bytes_stream();
    let result = loop {
        let chunk = tokio::select! {
            biased;
            _ = cancel.cancelled() => break Err(DownloadError::Cancelled),
            chunk = tokio::time::timeout(STALL_TIMEOUT, stream.next()) => match chunk {
                Ok(chunk) => chunk,
                Err(_) => break Err(DownloadError::Network {
                    filename: file.filename.to_string(),
                    message: format!("no data for {} seconds", STALL_TIMEOUT.as_secs()),
                }),
            },
        };
        let chunk = match chunk {
            None => break Ok(have),
            Some(Ok(chunk)) => chunk,
            Some(Err(error)) => break Err(network(error)),
        };
        if have + chunk.len() as u64 > file.bytes {
            break Err(DownloadError::TooLong {
                filename: file.filename.to_string(),
                expected: file.bytes,
            });
        }
        if let Err(error) = output.write_all(&chunk).await {
            break Err(disk(error));
        }
        have += chunk.len() as u64;
        on_progress(have);
    };
    // What arrived stays on disk either way, so the next attempt continues.
    output.flush().await.map_err(disk)?;
    drop(output);
    if matches!(result, Err(DownloadError::TooLong { .. })) {
        remove_if_present(part).await.map_err(disk)?;
    }
    result
}

/// `Content-Range: bytes <start>-<end>/<total>` with the start we asked for.
fn range_starts_at(response: &reqwest::Response, start: u64) -> bool {
    response
        .headers()
        .get(CONTENT_RANGE)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.strip_prefix("bytes "))
        .and_then(|range| range.split('-').next())
        .and_then(|first| first.trim().parse::<u64>().ok())
        == Some(start)
}

async fn existing_len(path: &Path) -> Option<u64> {
    fs::metadata(path)
        .await
        .ok()
        .filter(|meta| meta.is_file())
        .map(|meta| meta.len())
}

async fn remove_if_present(path: &Path) -> std::io::Result<()> {
    match fs::remove_file(path).await {
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(error),
        _ => Ok(()),
    }
}

/// Lower-case hex SHA-256 of a file, computed off the async threads.
pub async fn sha256_of(path: &Path) -> std::io::Result<String> {
    let path = path.to_path_buf();
    tokio::task::spawn_blocking(move || {
        let mut file = std::fs::File::open(path)?;
        let mut hasher = Sha256::new();
        std::io::copy(&mut file, &mut hasher)?;
        Ok(hasher
            .finalize()
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect())
    })
    .await
    .map_err(|error| std::io::Error::new(std::io::ErrorKind::Other, error))?
}

#[cfg(test)]
pub(crate) mod test_support {
    //! A small HTTP server for the download tests: one body, optional range
    //! support, and a way to cut the connection early.

    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;

    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    #[derive(Clone)]
    pub(crate) struct Served {
        pub body: Arc<Vec<u8>>,
        /// Answer range requests with 206. Otherwise always the whole body.
        pub ranges: bool,
        /// Close the connection after this many body bytes of a response.
        pub cut_after: Option<usize>,
        /// Status for every request instead of serving the body.
        pub status: Option<u16>,
        pub requests: Arc<AtomicUsize>,
        pub last_range_start: Arc<AtomicUsize>,
    }

    impl Served {
        pub(crate) fn new(body: Vec<u8>) -> Self {
            Self {
                body: Arc::new(body),
                ranges: true,
                cut_after: None,
                status: None,
                requests: Arc::new(AtomicUsize::new(0)),
                last_range_start: Arc::new(AtomicUsize::new(usize::MAX)),
            }
        }

        /// Starts serving and returns the address of the file.
        pub(crate) async fn start(&self) -> String {
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let address = listener.local_addr().unwrap();
            let served = self.clone();
            tokio::spawn(async move {
                loop {
                    let Ok((mut socket, _)) = listener.accept().await else {
                        break;
                    };
                    let served = served.clone();
                    tokio::spawn(async move {
                        let mut request = Vec::new();
                        let mut buffer = [0u8; 1024];
                        while !request.windows(4).any(|window| window == b"\r\n\r\n") {
                            match socket.read(&mut buffer).await {
                                Ok(0) | Err(_) => return,
                                Ok(n) => request.extend_from_slice(&buffer[..n]),
                            }
                        }
                        served.requests.fetch_add(1, Ordering::SeqCst);
                        let request = String::from_utf8_lossy(&request).to_ascii_lowercase();
                        let range_start = request
                            .lines()
                            .find_map(|line| line.strip_prefix("range: bytes="))
                            .and_then(|range| {
                                range.trim().trim_end_matches('-').parse::<usize>().ok()
                            });
                        if let Some(start) = range_start {
                            served.last_range_start.store(start, Ordering::SeqCst);
                        }

                        if let Some(status) = served.status {
                            let head = format!("HTTP/1.1 {status} Nope\r\ncontent-length: 0\r\nconnection: close\r\n\r\n");
                            let _ = socket.write_all(head.as_bytes()).await;
                            return;
                        }

                        let total = served.body.len();
                        let (head, body) = match range_start.filter(|_| served.ranges) {
                            Some(start) if start < total => (
                                format!(
                                    "HTTP/1.1 206 Partial Content\r\ncontent-range: bytes {start}-{}/{total}\r\ncontent-length: {}\r\nconnection: close\r\n\r\n",
                                    total - 1,
                                    total - start
                                ),
                                &served.body[start..],
                            ),
                            _ => (
                                format!("HTTP/1.1 200 OK\r\ncontent-length: {total}\r\nconnection: close\r\n\r\n"),
                                &served.body[..],
                            ),
                        };
                        let body = match served.cut_after {
                            Some(limit) => &body[..limit.min(body.len())],
                            None => body,
                        };
                        let _ = socket.write_all(head.as_bytes()).await;
                        let _ = socket.write_all(body).await;
                        let _ = socket.shutdown().await;
                    });
                }
            });
            format!("http://{address}/file.gguf")
        }
    }

    /// A catalog entry for `body`, with its real size and hash.
    pub(crate) fn file_for(filename: &'static str, body: &[u8]) -> super::ModelFile {
        use sha2::{Digest, Sha256};
        let hash: String = Sha256::digest(body)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        super::ModelFile {
            filename,
            bytes: body.len() as u64,
            sha256: Box::leak(hash.into_boxed_str()),
        }
    }

    pub(crate) fn sample_body(len: usize) -> Vec<u8> {
        (0..len).map(|i| (i * 31 % 251) as u8).collect()
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::Ordering;

    use super::test_support::{file_for, sample_body, Served};
    use super::*;

    fn client() -> reqwest::Client {
        reqwest::Client::builder().no_proxy().build().unwrap()
    }

    async fn fetch(
        url: &str,
        dest: &Path,
        file: &ModelFile,
        cancel: &CancellationToken,
    ) -> (Result<(), DownloadError>, Vec<u64>) {
        let mut seen = Vec::new();
        let result = fetch_file(&client(), url, dest, file, cancel, &mut |bytes| {
            seen.push(bytes)
        })
        .await;
        (result, seen)
    }

    #[tokio::test]
    async fn downloads_verifies_and_renames() {
        let body = sample_body(200_000);
        let file = file_for("model.gguf", &body);
        let served = Served::new(body.clone());
        let url = served.start().await;
        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("sub/model.gguf");

        let (result, seen) = fetch(&url, &dest, &file, &CancellationToken::new()).await;
        result.unwrap();
        assert_eq!(std::fs::read(&dest).unwrap(), body);
        assert!(!part_path(&dest).exists());
        assert_eq!(seen.first(), Some(&0));
        assert_eq!(seen.last(), Some(&200_000));
        assert!(
            seen.windows(2).all(|pair| pair[0] <= pair[1]),
            "progress never goes back"
        );
    }

    #[tokio::test]
    async fn a_complete_file_is_not_downloaded_again() {
        let body = sample_body(1000);
        let file = file_for("model.gguf", &body);
        let served = Served::new(body.clone());
        let url = served.start().await;
        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("model.gguf");
        std::fs::write(&dest, &body).unwrap();

        let (result, seen) = fetch(&url, &dest, &file, &CancellationToken::new()).await;
        result.unwrap();
        assert_eq!(seen, [1000]);
        assert_eq!(served.requests.load(Ordering::SeqCst), 0);
    }

    #[tokio::test]
    async fn an_interrupted_download_continues_where_it_stopped() {
        let body = sample_body(100_000);
        let file = file_for("model.gguf", &body);
        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("model.gguf");

        let mut cut = Served::new(body.clone());
        cut.cut_after = Some(30_000);
        let url = cut.start().await;
        let (result, _) = fetch(&url, &dest, &file, &CancellationToken::new()).await;
        let error = result.unwrap_err();
        assert!(
            matches!(
                error,
                DownloadError::Incomplete { .. } | DownloadError::Network { .. }
            ),
            "{error:?}"
        );
        let kept = std::fs::metadata(part_path(&dest)).unwrap().len();
        assert!(kept > 0 && kept <= 30_000, "{kept}");
        assert!(!dest.exists());

        let whole = Served::new(body.clone());
        let url = whole.start().await;
        let (result, seen) = fetch(&url, &dest, &file, &CancellationToken::new()).await;
        result.unwrap();
        assert_eq!(whole.last_range_start.load(Ordering::SeqCst) as u64, kept);
        assert_eq!(
            seen.first(),
            Some(&kept),
            "progress starts at what was kept"
        );
        assert_eq!(std::fs::read(&dest).unwrap(), body);
    }

    #[tokio::test]
    async fn a_server_without_range_support_starts_over() {
        let body = sample_body(50_000);
        let file = file_for("model.gguf", &body);
        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("model.gguf");
        std::fs::write(part_path(&dest), &body[..20_000]).unwrap();

        let mut served = Served::new(body.clone());
        served.ranges = false;
        let url = served.start().await;
        let (result, seen) = fetch(&url, &dest, &file, &CancellationToken::new()).await;
        result.unwrap();
        assert_eq!(
            &seen[..2],
            [20_000, 0],
            "progress is reset when the file starts over"
        );
        assert_eq!(std::fs::read(&dest).unwrap(), body);
    }

    #[tokio::test]
    async fn wrong_content_is_removed_and_reported() {
        let body = sample_body(10_000);
        let file = file_for("model.gguf", &body);
        let mut other = body.clone();
        other[5000] ^= 0xff;
        let served = Served::new(other);
        let url = served.start().await;
        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("model.gguf");

        let (result, _) = fetch(&url, &dest, &file, &CancellationToken::new()).await;
        assert!(
            matches!(result, Err(DownloadError::Checksum { .. })),
            "{result:?}"
        );
        assert!(!dest.exists());
        assert!(
            !part_path(&dest).exists(),
            "a file that failed the check cannot be resumed"
        );
    }

    #[tokio::test]
    async fn a_longer_file_than_expected_is_refused() {
        let body = sample_body(10_000);
        let file = file_for("model.gguf", &body[..4000]);
        let served = Served::new(body);
        let url = served.start().await;
        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("model.gguf");

        let (result, _) = fetch(&url, &dest, &file, &CancellationToken::new()).await;
        assert!(
            matches!(result, Err(DownloadError::TooLong { .. })),
            "{result:?}"
        );
        assert!(!dest.exists());
        assert!(!part_path(&dest).exists());
    }

    #[tokio::test]
    async fn a_refusal_of_the_server_is_reported_with_its_status() {
        let body = sample_body(100);
        let file = file_for("model.gguf", &body);
        let mut served = Served::new(body);
        served.status = Some(404);
        let url = served.start().await;
        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("model.gguf");

        let (result, _) = fetch(&url, &dest, &file, &CancellationToken::new()).await;
        match result {
            Err(DownloadError::Status {
                status: 404,
                filename,
            }) => assert_eq!(filename, "model.gguf"),
            other => panic!("{other:?}"),
        }
    }

    #[tokio::test]
    async fn cancelling_stops_and_keeps_what_arrived() {
        let body = sample_body(100_000);
        let file = file_for("model.gguf", &body);
        let served = Served::new(body);
        let url = served.start().await;
        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("model.gguf");

        let cancel = CancellationToken::new();
        cancel.cancel();
        let (result, _) = fetch(&url, &dest, &file, &cancel).await;
        assert!(
            matches!(result, Err(DownloadError::Cancelled)),
            "{result:?}"
        );
        assert!(!dest.exists());
    }

    #[tokio::test]
    async fn an_oversized_leftover_is_discarded() {
        let body = sample_body(5000);
        let file = file_for("model.gguf", &body);
        let served = Served::new(body.clone());
        let url = served.start().await;
        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("model.gguf");
        std::fs::write(part_path(&dest), vec![1u8; 9000]).unwrap();
        std::fs::write(&dest, vec![1u8; 12]).unwrap();

        let (result, _) = fetch(&url, &dest, &file, &CancellationToken::new()).await;
        result.unwrap();
        assert_eq!(std::fs::read(&dest).unwrap(), body);
    }

    #[tokio::test]
    async fn fetch_model_downloads_every_file_and_reports_the_whole_model() {
        use crate::qwen_asr_engine::catalog::ModelSpec;

        let model_body = sample_body(60_000);
        let mmproj_body = sample_body(20_000);
        let spec = ModelSpec {
            name: "test-model",
            description: "for tests",
            repository: "owner/repo",
            revision: "0000000000000000000000000000000000000000",
            model: file_for("model.gguf", &model_body),
            mmproj: file_for("mmproj.gguf", &mmproj_body),
        };
        let model_url = Served::new(model_body.clone()).start().await;
        let mmproj_url = Served::new(mmproj_body.clone()).start().await;
        let dir = tempfile::tempdir().unwrap();
        // Half of the second file is already there from an earlier attempt.
        std::fs::write(dir.path().join("mmproj.gguf.part"), &mmproj_body[..10_000]).unwrap();

        let url_of = |file: &ModelFile| {
            if file.filename == "model.gguf" {
                model_url.clone()
            } else {
                mmproj_url.clone()
            }
        };
        let mut seen = Vec::new();
        fetch_model(
            &client(),
            &spec,
            dir.path(),
            &url_of,
            &CancellationToken::new(),
            &mut |bytes| seen.push(bytes),
        )
        .await
        .unwrap();

        assert_eq!(
            std::fs::read(dir.path().join("model.gguf")).unwrap(),
            model_body
        );
        assert_eq!(
            std::fs::read(dir.path().join("mmproj.gguf")).unwrap(),
            mmproj_body
        );
        assert_eq!(
            seen.first(),
            Some(&10_000),
            "the earlier half counts from the start"
        );
        assert_eq!(seen.last(), Some(&80_000));
        assert!(seen.windows(2).all(|pair| pair[0] <= pair[1]), "{seen:?}");
    }

    #[test]
    fn progress_meter_reports_first_last_and_a_few_times_a_second() {
        let start = Instant::now();
        let mut meter = ProgressMeter::new(1000 * 1024 * 1024);
        let first = meter.update(start, 0).unwrap();
        assert_eq!(first.percent(), 0);
        assert_eq!(first.speed_mbps, 0.0);

        assert_eq!(
            meter.update(start + Duration::from_millis(100), 5 * 1024 * 1024),
            None
        );

        let second = meter
            .update(start + Duration::from_millis(500), 50 * 1024 * 1024)
            .unwrap();
        assert_eq!(second.percent(), 5);
        assert!(
            (second.speed_mbps - 100.0).abs() < 0.01,
            "{}",
            second.speed_mbps
        );

        // The end is always reported, however soon it comes.
        let last = meter
            .update(start + Duration::from_millis(501), 1000 * 1024 * 1024)
            .unwrap();
        assert_eq!(last.percent(), 100);
    }

    #[test]
    fn percent_is_100_only_when_complete() {
        let progress = |downloaded_bytes| Progress {
            downloaded_bytes,
            total_bytes: 2_520_744_608,
            speed_mbps: 0.0,
        };
        assert_eq!(progress(2_520_744_607).percent(), 99);
        assert_eq!(progress(2_520_744_608).percent(), 100);
        assert_eq!(progress(9_999_999_999).percent(), 100);
        assert_eq!(
            Progress {
                downloaded_bytes: 5,
                total_bytes: 0,
                speed_mbps: 0.0
            }
            .percent(),
            0
        );
    }
}
