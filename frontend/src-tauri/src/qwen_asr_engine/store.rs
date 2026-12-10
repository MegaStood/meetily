//! Where a Qwen3-ASR model lives on disk and whether it is complete.
//!
//! A model is a folder `<models>/qwen-asr/<name>/` with the two files of its
//! catalog entry. A file that is still being downloaded has `.part` added to
//! its name and gets its final name only after its size and hash were checked,
//! so a file under its final name with the right size is a verified file.

use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::catalog::{ModelFile, ModelSpec};

/// Folder below the app's models directory that holds all Qwen3-ASR models.
const ENGINE_FOLDER: &str = "qwen-asr";

/// State of a model, in the shape the frontend already knows from the other
/// engines.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum ModelStatus {
    Available,
    Missing,
    Downloading {
        progress: u8,
    },
    Error(String),
    Corrupted {
        file_size: u64,
        expected_min_size: u64,
    },
}

/// The two files of an installed model.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelFiles {
    pub model: PathBuf,
    pub mmproj: PathBuf,
}

/// What is on disk for one file of a model.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileState {
    /// The verified file.
    Complete,
    /// Nothing, or a partial download of this many bytes.
    Incomplete { downloaded: u64 },
    /// A file under the final name with the wrong size.
    WrongSize { found: u64 },
}

pub fn model_dir(models_dir: &Path, spec: &ModelSpec) -> PathBuf {
    models_dir.join(ENGINE_FOLDER).join(spec.name)
}

/// Name of a file while it is being downloaded.
pub fn part_path(path: &Path) -> PathBuf {
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(".part");
    path.with_file_name(name)
}

fn file_len(path: &Path) -> Option<u64> {
    std::fs::metadata(path)
        .ok()
        .filter(|meta| meta.is_file())
        .map(|meta| meta.len())
}

pub fn file_state(model_dir: &Path, file: &ModelFile) -> FileState {
    let path = model_dir.join(file.filename);
    match file_len(&path) {
        Some(found) if found == file.bytes => FileState::Complete,
        Some(found) => FileState::WrongSize { found },
        None => FileState::Incomplete {
            downloaded: file_len(&part_path(&path)).unwrap_or(0).min(file.bytes),
        },
    }
}

/// Bytes of the model that are already on disk (complete files and partial
/// downloads).
pub fn downloaded_bytes(models_dir: &Path, spec: &ModelSpec) -> u64 {
    let dir = model_dir(models_dir, spec);
    spec.files()
        .iter()
        .map(|file| match file_state(&dir, file) {
            FileState::Complete => file.bytes,
            FileState::Incomplete { downloaded } => downloaded,
            FileState::WrongSize { .. } => 0,
        })
        .sum()
}

/// State of a model that is not being downloaded right now.
pub fn status(models_dir: &Path, spec: &ModelSpec) -> ModelStatus {
    let dir = model_dir(models_dir, spec);
    let mut complete = 0;
    for file in spec.files() {
        match file_state(&dir, file) {
            FileState::Complete => complete += 1,
            FileState::Incomplete { .. } => {}
            FileState::WrongSize { found } => {
                return ModelStatus::Corrupted {
                    file_size: found,
                    expected_min_size: file.bytes,
                }
            }
        }
    }
    if complete == spec.files().len() {
        ModelStatus::Available
    } else {
        ModelStatus::Missing
    }
}

/// The files of a complete model, or `None` when it is not (fully) there.
pub fn installed_files(models_dir: &Path, spec: &ModelSpec) -> Option<ModelFiles> {
    (status(models_dir, spec) == ModelStatus::Available).then(|| {
        let dir = model_dir(models_dir, spec);
        ModelFiles {
            model: dir.join(spec.model.filename),
            mmproj: dir.join(spec.mmproj.filename),
        }
    })
}

/// Removes the model's files, partial downloads included. Only the files the
/// catalog names are touched; the folder goes too when nothing else is in it.
pub fn delete(models_dir: &Path, spec: &ModelSpec) -> io::Result<()> {
    let dir = model_dir(models_dir, spec);
    for file in spec.files() {
        let path = dir.join(file.filename);
        for candidate in [part_path(&path), path] {
            match std::fs::remove_file(&candidate) {
                Ok(()) => {}
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                Err(error) => return Err(error),
            }
        }
    }
    // Fails when the folder holds something else, which is then left alone.
    let _ = std::fs::remove_dir(&dir);
    Ok(())
}

#[cfg(test)]
pub(crate) mod test_support {
    use super::*;

    /// A tiny stand-in for a catalog entry.
    pub(crate) fn small_spec() -> ModelSpec {
        ModelSpec {
            name: "test-model",
            description: "for tests",
            repository: "owner/repo",
            revision: "0000000000000000000000000000000000000000",
            model: ModelFile {
                filename: "model.gguf",
                bytes: 10,
                sha256: "unused",
            },
            mmproj: ModelFile {
                filename: "mmproj.gguf",
                bytes: 4,
                sha256: "unused",
            },
        }
    }

    /// Puts complete files of the right sizes in place.
    pub(crate) fn install(models_dir: &Path, spec: &ModelSpec) {
        let dir = model_dir(models_dir, spec);
        std::fs::create_dir_all(&dir).unwrap();
        for file in spec.files() {
            std::fs::write(dir.join(file.filename), vec![7u8; file.bytes as usize]).unwrap();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::test_support::{install, small_spec};
    use super::*;

    #[test]
    fn nothing_on_disk_is_missing() {
        let models = tempfile::tempdir().unwrap();
        let spec = small_spec();
        assert_eq!(status(models.path(), &spec), ModelStatus::Missing);
        assert_eq!(installed_files(models.path(), &spec), None);
        assert_eq!(downloaded_bytes(models.path(), &spec), 0);
    }

    #[test]
    fn both_files_with_the_right_size_are_available() {
        let models = tempfile::tempdir().unwrap();
        let spec = small_spec();
        install(models.path(), &spec);
        assert_eq!(status(models.path(), &spec), ModelStatus::Available);
        let files = installed_files(models.path(), &spec).unwrap();
        assert_eq!(
            files.model,
            models.path().join("qwen-asr/test-model/model.gguf")
        );
        assert_eq!(
            files.mmproj,
            models.path().join("qwen-asr/test-model/mmproj.gguf")
        );
        assert_eq!(downloaded_bytes(models.path(), &spec), 14);
    }

    #[test]
    fn a_partial_download_counts_but_is_not_available() {
        let models = tempfile::tempdir().unwrap();
        let spec = small_spec();
        let dir = model_dir(models.path(), &spec);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("model.gguf"), [0u8; 10]).unwrap();
        std::fs::write(dir.join("mmproj.gguf.part"), [0u8; 3]).unwrap();
        assert_eq!(status(models.path(), &spec), ModelStatus::Missing);
        assert_eq!(
            file_state(&dir, &spec.mmproj),
            FileState::Incomplete { downloaded: 3 }
        );
        assert_eq!(downloaded_bytes(models.path(), &spec), 13);
        assert_eq!(installed_files(models.path(), &spec), None);
    }

    #[test]
    fn a_file_of_the_wrong_size_is_reported_as_corrupted() {
        let models = tempfile::tempdir().unwrap();
        let spec = small_spec();
        install(models.path(), &spec);
        let dir = model_dir(models.path(), &spec);
        std::fs::write(dir.join("mmproj.gguf"), [0u8; 2]).unwrap();
        assert_eq!(
            status(models.path(), &spec),
            ModelStatus::Corrupted {
                file_size: 2,
                expected_min_size: 4
            }
        );
        assert_eq!(installed_files(models.path(), &spec), None);
    }

    #[test]
    fn part_path_adds_a_suffix_to_the_whole_name() {
        assert_eq!(
            part_path(Path::new("/m/qwen-asr/x/model.gguf")),
            Path::new("/m/qwen-asr/x/model.gguf.part")
        );
    }

    #[test]
    fn delete_removes_only_the_model_files() {
        let models = tempfile::tempdir().unwrap();
        let spec = small_spec();
        install(models.path(), &spec);
        let dir = model_dir(models.path(), &spec);
        std::fs::write(dir.join("model.gguf.part"), [0u8; 1]).unwrap();
        std::fs::write(dir.join("notes.txt"), b"mine").unwrap();

        delete(models.path(), &spec).unwrap();
        assert_eq!(status(models.path(), &spec), ModelStatus::Missing);
        assert!(!dir.join("model.gguf").exists());
        assert!(!dir.join("model.gguf.part").exists());
        assert!(
            dir.join("notes.txt").exists(),
            "a file the catalog does not name is kept"
        );

        std::fs::remove_file(dir.join("notes.txt")).unwrap();
        delete(models.path(), &spec).unwrap();
        assert!(!dir.exists(), "an empty model folder is removed");
    }

    #[test]
    fn status_has_the_shape_the_frontend_expects() {
        assert_eq!(
            serde_json::to_string(&ModelStatus::Available).unwrap(),
            r#""Available""#
        );
        assert_eq!(
            serde_json::to_string(&ModelStatus::Downloading { progress: 40 }).unwrap(),
            r#"{"Downloading":{"progress":40}}"#
        );
    }
}
