//! The Qwen3-ASR models the app can download.
//!
//! Every file is pinned to one commit of its repository and listed with its
//! exact size and SHA-256, so a download is either the expected file or an
//! error.

/// One file of a model.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ModelFile {
    pub filename: &'static str,
    pub bytes: u64,
    /// Lower-case hex SHA-256 of the whole file.
    pub sha256: &'static str,
}

/// A downloadable model: the text model and its audio encoder.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ModelSpec {
    /// The name used in commands, settings and the folder on disk.
    pub name: &'static str,
    pub description: &'static str,
    /// Hugging Face repository, `owner/name`.
    pub repository: &'static str,
    /// Commit of the repository the files are taken from.
    pub revision: &'static str,
    pub model: ModelFile,
    /// The audio encoder ("mmproj" in llama.cpp terms).
    pub mmproj: ModelFile,
}

impl ModelSpec {
    pub fn files(&self) -> [&ModelFile; 2] {
        [&self.model, &self.mmproj]
    }

    pub fn total_bytes(&self) -> u64 {
        self.files().iter().map(|file| file.bytes).sum()
    }

    pub fn size_mb(&self) -> u32 {
        (self.total_bytes() / (1024 * 1024)) as u32
    }

    /// Where `file` is downloaded from.
    pub fn url(&self, file: &ModelFile) -> String {
        format!(
            "https://huggingface.co/{}/resolve/{}/{}",
            self.repository, self.revision, file.filename
        )
    }
}

/// The model used when a request names none.
pub const DEFAULT_MODEL: &str = "qwen3-asr-1.7b-q8";

const CATALOG: &[ModelSpec] = &[ModelSpec {
    name: DEFAULT_MODEL,
    description:
        "Qwen3-ASR 1.7B. 30 languages, including Cantonese, Mandarin and English in one meeting.",
    repository: "ggml-org/Qwen3-ASR-1.7B-GGUF",
    revision: "3b2c29585c2180452ccb14d3b6b58127f352400d",
    model: ModelFile {
        filename: "Qwen3-ASR-1.7B-Q8_0.gguf",
        bytes: 2_165_035_232,
        sha256: "cd5f5ce9d7c9c03ff47d54d7f2726e63a39e61e3001640c5d08b6e4d3aed1e6d",
    },
    mmproj: ModelFile {
        filename: "mmproj-Qwen3-ASR-1.7B-Q8_0.gguf",
        bytes: 355_709_376,
        sha256: "24eaf9a96fa94fe36ed0c1de68d44cccdb3f2229ee614e5b1b5bab951bc37883",
    },
}];

pub fn all() -> &'static [ModelSpec] {
    CATALOG
}

pub fn find(name: &str) -> Option<&'static ModelSpec> {
    CATALOG.iter().find(|spec| spec.name == name)
}

/// The named model, or the default one when no name is given.
pub fn find_or_default(name: Option<&str>) -> Option<&'static ModelSpec> {
    find(name.unwrap_or(DEFAULT_MODEL))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_model_is_in_the_catalog() {
        let spec = find(DEFAULT_MODEL).expect("default model");
        assert_eq!(find_or_default(None), Some(spec));
        assert_eq!(find_or_default(Some(DEFAULT_MODEL)), Some(spec));
        assert_eq!(find_or_default(Some("no-such-model")), None);
    }

    #[test]
    fn every_entry_is_fully_pinned() {
        for spec in all() {
            assert_eq!(spec.revision.len(), 40, "{}: a full commit id", spec.name);
            assert!(spec.revision.chars().all(|c| c.is_ascii_hexdigit()));
            for file in spec.files() {
                assert!(file.bytes > 0, "{}", file.filename);
                assert_eq!(file.sha256.len(), 64, "{}", file.filename);
                assert!(
                    file.sha256
                        .chars()
                        .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase()),
                    "{}: lower-case hex",
                    file.filename
                );
                assert!(file.filename.ends_with(".gguf"));
            }
            assert_ne!(spec.model.filename, spec.mmproj.filename);
        }
    }

    #[test]
    fn names_are_unique_and_safe_as_folder_names() {
        let mut names: Vec<_> = all().iter().map(|spec| spec.name).collect();
        for name in &names {
            assert!(
                name.chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '.'),
                "{name}"
            );
        }
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), all().len());
    }

    #[test]
    fn url_points_at_the_pinned_commit() {
        let spec = find(DEFAULT_MODEL).unwrap();
        assert_eq!(
            spec.url(&spec.mmproj),
            "https://huggingface.co/ggml-org/Qwen3-ASR-1.7B-GGUF/resolve/3b2c29585c2180452ccb14d3b6b58127f352400d/mmproj-Qwen3-ASR-1.7B-Q8_0.gguf"
        );
        assert_eq!(spec.total_bytes(), 2_165_035_232 + 355_709_376);
        assert_eq!(spec.size_mb(), 2403);
    }
}
