//! The ONNX model files the Accurate engine needs on DirectML.
//!
//! The CUDA and processor modes use the bundled safetensors weights; DirectML
//! runs ONNX graphs instead (about 123 MB), so they are downloaded on first
//! use rather than making every installer bigger. Each file is pinned to one
//! commit of the speakrs model repository with its size and SHA-256, and goes
//! through the app's resumable, verified downloader.

use std::path::{Path, PathBuf};

use tokio_util::sync::CancellationToken;

use crate::qwen_asr_engine::catalog::ModelFile;
use crate::qwen_asr_engine::download::fetch_file;
pub use crate::qwen_asr_engine::download::DownloadError;
use crate::qwen_asr_engine::store::{file_state, FileState};

/// Hugging Face repository and commit (speakrs 0.8.1's `MODEL_REVISION`).
pub const REPOSITORY: &str = "avencera/speakrs-models";
pub const REVISION: &str = "67f963b6a1d94fcd4678948237b3cc8bd69bf1d8";

/// Folder below the app's models directory.
const FOLDER: &str = "speakrs-onnx";

const fn file(filename: &'static str, bytes: u64, sha256: &'static str) -> ModelFile {
    ModelFile {
        filename,
        bytes,
        sha256,
    }
}

/// speakrs's `required_model_files(DirectMl)`, less
/// `wespeaker-voxceleb-resnet34.onnx.data` (26 MB that no graph refers to).
pub const FILES: &[ModelFile] = &[
    file(
        "plda_lda.npy",
        131_200,
        "e20c9b012bebd1aabda5a38a127e63a43cf35debdc502715fc143e2fb6bc3c4b",
    ),
    file(
        "plda_tr.npy",
        131_200,
        "e700b68cb319de3fafb5fa093eb9222c23c447084741f8d3a533640d425510ee",
    ),
    file(
        "plda_mu.npy",
        1_152,
        "d286d48acf99bbc1ed1502fed0a3e361ae5626ce1870c8be9f7397c5e47886c6",
    ),
    file(
        "plda_psi.npy",
        1_152,
        "d7128c9ed2f28a9781971805131129f077c04f948e2df12e52dcdb99f2b4e5f5",
    ),
    file(
        "plda_mean1.npy",
        2_176,
        "e424c0c352182aa8e0f555dec1f3b30e29a20b9ed6b25d339f112af92e51e36f",
    ),
    file(
        "plda_mean2.npy",
        640,
        "6f6fb708a2037197b5b84ffeaa8f140cb878088fbecd6ab042ad26a7691bd2cf",
    ),
    file(
        "wespeaker-voxceleb-resnet34.min_num_samples.txt",
        4,
        "e4df891c484d7abb985dadf539fa1883a646dab6337af5cae4159c587b7050cc",
    ),
    file(
        "segmentation-3.0.onnx",
        5_916_308,
        "038b971741ed623af9773ecafdefa4b7bc523520099c2a68f8568b24189e8ad9",
    ),
    file(
        "segmentation-3.0-b32.onnx",
        6_178_495,
        "94deac93dacc90d3191511f87f6f4d8517e3b2f5e10a449a851bcbf0ba9cdc94",
    ),
    file(
        "wespeaker-voxceleb-resnet34.onnx",
        26_894_815,
        "203a4c67112167580ab1fcb62f4568c633499fb283805890aebe1c48564fcc0f",
    ),
    file(
        "wespeaker-voxceleb-resnet34-b64.onnx",
        28_187_327,
        "c4c29d077b40404ae141b951a945fdf670fdebffef3a6fb0370bdb8ed191c1c0",
    ),
    file(
        "wespeaker-fbank.onnx",
        110_476,
        "67e4e9772eb344eafdbae0ca14b82129e67ade4bb980eb99e49f3d2a3c01a4a9",
    ),
    file(
        "wespeaker-fbank-b32.onnx",
        110_476,
        "5cd98072f28a02358200213e2ff00551ecf170ed7f382a2131f5c8a745fc2263",
    ),
    file(
        "wespeaker-multimask-tail.onnx",
        26_777_461,
        "3695eeb26e875c606d5b5d82314f08dbcbb685d691837c035d7ea690863c64ea",
    ),
    file(
        "wespeaker-multimask-tail-b32.onnx",
        28_683_218,
        "2cd6b4d911dfe2014024563a7337e7ad23b1b0037a5dd9a5bbad3f56cc77a369",
    ),
];

pub fn total_bytes() -> u64 {
    FILES.iter().map(|file| file.bytes).sum()
}

/// Where the files go: `<models>/speakrs-onnx/<commit>`, so a new pin never
/// mixes with old files.
pub fn models_dir(models_root: &Path) -> PathBuf {
    models_root.join(FOLDER).join(&REVISION[..12])
}

pub fn url(file: &ModelFile) -> String {
    format!(
        "https://huggingface.co/{REPOSITORY}/resolve/{REVISION}/{}",
        file.filename
    )
}

/// Bytes still to download (complete files have the expected size; their
/// checksum was checked when they were renamed into place).
pub fn missing_bytes(dir: &Path) -> u64 {
    FILES
        .iter()
        .map(|file| match file_state(dir, file) {
            FileState::Complete => 0,
            FileState::Incomplete { downloaded } => file.bytes - downloaded,
            FileState::WrongSize { .. } => file.bytes,
        })
        .sum()
}

/// Downloads whatever is missing into `dir`. `on_progress` gets the percentage
/// of all files on disk, at most once per whole percent.
pub async fn ensure(
    client: &reqwest::Client,
    dir: &Path,
    cancel: &CancellationToken,
    on_progress: &mut (dyn FnMut(u8) + Send),
) -> Result<(), DownloadError> {
    if missing_bytes(dir) == 0 {
        return Ok(());
    }
    tokio::fs::create_dir_all(dir)
        .await
        .map_err(|e| DownloadError::Disk {
            filename: dir.display().to_string(),
            message: e.to_string(),
        })?;
    let total = total_bytes();
    let mut done = 0u64;
    let mut last = None;
    for file in FILES {
        let mut report = |bytes: u64| {
            let percent = percent(done + bytes, total);
            if last != Some(percent) {
                last = Some(percent);
                on_progress(percent);
            }
        };
        fetch_file(
            client,
            &url(file),
            &dir.join(file.filename),
            file,
            cancel,
            &mut report,
        )
        .await?;
        done += file.bytes;
    }
    Ok(())
}

fn percent(bytes: u64, total: u64) -> u8 {
    if total == 0 {
        return 100;
    }
    ((bytes.min(total) * 100) / total) as u8
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_catalog_is_what_speakrs_loads_on_directml() {
        let mut ours: Vec<&str> = FILES.iter().map(|f| f.filename).collect();
        ours.push("wespeaker-voxceleb-resnet34.onnx.data");
        ours.sort_unstable();
        let mut wanted =
            speakrs::models::required_model_files(speakrs::ExecutionMode::DirectMl { adapter: 0 });
        wanted.sort_unstable();
        assert_eq!(ours, wanted);
    }

    #[test]
    fn every_file_is_pinned_with_a_full_checksum() {
        for file in FILES {
            assert_eq!(file.sha256.len(), 64, "{}", file.filename);
            assert!(file.sha256.chars().all(|c| c.is_ascii_hexdigit()));
            assert!(file.bytes > 0);
        }
        assert_eq!(total_bytes(), 123_126_100);
        assert!(url(&FILES[0]).ends_with(&format!("/resolve/{REVISION}/plda_lda.npy")));
    }

    #[test]
    fn missing_bytes_count_partial_and_absent_files() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(missing_bytes(dir.path()), total_bytes());
        let first = &FILES[0];
        std::fs::write(
            dir.path().join(first.filename),
            vec![0u8; first.bytes as usize],
        )
        .unwrap();
        assert_eq!(missing_bytes(dir.path()), total_bytes() - first.bytes);
        assert_eq!(
            models_dir(Path::new("/m")),
            Path::new("/m/speakrs-onnx/67f963b6a1d9")
        );
    }

    #[test]
    fn percent_is_bounded() {
        assert_eq!(percent(0, 200), 0);
        assert_eq!(percent(100, 200), 50);
        assert_eq!(percent(300, 200), 100);
        assert_eq!(percent(5, 0), 100);
    }

    /// Downloads the real files (123 MB):
    /// `cargo test -p meetily --lib directml_models -- --ignored`
    #[tokio::test]
    #[ignore]
    async fn real_files_download_and_verify() {
        let dir = tempfile::tempdir().unwrap();
        let client = reqwest::Client::new();
        let mut seen = Vec::new();
        ensure(&client, dir.path(), &CancellationToken::new(), &mut |p| {
            seen.push(p)
        })
        .await
        .unwrap();
        assert_eq!(missing_bytes(dir.path()), 0);
        assert_eq!(seen.last(), Some(&100));
    }
}
