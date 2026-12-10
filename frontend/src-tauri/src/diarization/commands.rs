//! Commands for speaker labels: which engines this machine offers, and the
//! speakers of a stored meeting.

use log::info;
use serde::Serialize;
use tauri::{AppHandle, Manager, Runtime};

use super::gpu::{self, GpuStatus};
use crate::state::AppState;

/// The speaker engines this machine offers, for the Import and Enhance dialogs.
/// Fast always works; Accurate needs a ready Nvidia card.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SpeakerEngines {
    pub accurate_available: bool,
    /// One line to show next to the Accurate choice.
    pub accurate_note: String,
    pub gpu: GpuStatus,
}

impl SpeakerEngines {
    pub fn for_status(status: GpuStatus) -> Self {
        Self {
            accurate_available: status.is_ready(),
            accurate_note: status.note(),
            gpu: status,
        }
    }
}

/// Asks the Nvidia driver once (on a blocking thread) which engines can run.
#[tauri::command]
pub async fn get_speaker_engines_command() -> Result<SpeakerEngines, String> {
    tokio::task::spawn_blocking(|| SpeakerEngines::for_status(gpu::status().clone()))
        .await
        .map_err(|e| format!("Could not check the graphics card: {}", e))
}

/// Longest speaker name accepted, in characters.
pub const MAX_SPEAKER_NAME_CHARS: usize = 60;

/// Checks a new speaker name and returns it trimmed.
pub fn clean_speaker_name(name: &str) -> Result<String, String> {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return Err("A speaker name cannot be empty".to_string());
    }
    if trimmed.chars().count() > MAX_SPEAKER_NAME_CHARS {
        return Err(format!(
            "A speaker name can have at most {MAX_SPEAKER_NAME_CHARS} characters"
        ));
    }
    if trimmed.chars().any(char::is_control) {
        return Err("A speaker name cannot contain line breaks or tabs".to_string());
    }
    Ok(trimmed.to_string())
}

/// Renames one speaker in one meeting: every row labelled `from` gets `to`.
/// Renaming to a name already used in the meeting merges the two speakers,
/// which is how a speaker the diarizer split in two is put back together.
/// Returns the number of rows changed.
pub async fn rename_speaker(
    pool: &sqlx::SqlitePool,
    meeting_id: &str,
    from: &str,
    to: &str,
) -> Result<u64, sqlx::Error> {
    let result =
        sqlx::query("UPDATE transcripts SET speaker = ? WHERE meeting_id = ? AND speaker = ?")
            .bind(to)
            .bind(meeting_id)
            .bind(from)
            .execute(pool)
            .await?;
    Ok(result.rows_affected())
}

/// One speaker of a meeting and how many transcript rows they have.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, sqlx::FromRow)]
pub struct MeetingSpeaker {
    pub name: String,
    pub rows: i64,
}

/// The speakers of a meeting, in the order they first speak.
pub async fn meeting_speakers(
    pool: &sqlx::SqlitePool,
    meeting_id: &str,
) -> Result<Vec<MeetingSpeaker>, sqlx::Error> {
    sqlx::query_as(
        "SELECT speaker AS name, COUNT(*) AS rows FROM transcripts
         WHERE meeting_id = ? AND speaker IS NOT NULL AND speaker != ''
         GROUP BY speaker
         ORDER BY MIN(COALESCE(audio_start_time, 0)), speaker",
    )
    .bind(meeting_id)
    .fetch_all(pool)
    .await
}

#[tauri::command]
pub async fn get_meeting_speakers_command<R: Runtime>(
    app: AppHandle<R>,
    meeting_id: String,
) -> Result<Vec<MeetingSpeaker>, String> {
    let state = app
        .try_state::<AppState>()
        .ok_or_else(|| "App state not available".to_string())?;
    meeting_speakers(state.db_manager.pool(), &meeting_id)
        .await
        .map_err(|e| format!("Reading the speakers failed: {e}"))
}

#[tauri::command]
pub async fn rename_meeting_speaker_command<R: Runtime>(
    app: AppHandle<R>,
    meeting_id: String,
    from: String,
    to: String,
) -> Result<u64, String> {
    let to = clean_speaker_name(&to)?;
    let state = app
        .try_state::<AppState>()
        .ok_or_else(|| "App state not available".to_string())?;
    let changed = rename_speaker(state.db_manager.pool(), &meeting_id, &from, &to)
        .await
        .map_err(|e| format!("Renaming the speaker failed: {e}"))?;
    info!("Renamed a speaker in meeting {meeting_id}: {changed} rows");
    Ok(changed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn engines_offer_accurate_only_with_a_ready_card() {
        let none = SpeakerEngines::for_status(GpuStatus::NoCard);
        assert!(!none.accurate_available);
        assert_eq!(none.accurate_note, "Needs an Nvidia RTX graphics card");
        let ready =
            SpeakerEngines::for_status(gpu::judge("NVIDIA GeForce RTX 5070", (12, 0), 12 << 30));
        assert!(ready.accurate_available);
        assert_eq!(ready.accurate_note, "Uses your NVIDIA GeForce RTX 5070");
        let json = serde_json::to_value(&ready).unwrap();
        assert_eq!(json["accurateAvailable"], true);
        assert_eq!(json["gpu"]["state"], "ready");
    }

    #[test]
    fn names_are_trimmed_and_checked() {
        assert_eq!(clean_speaker_name("  陳大文 ").unwrap(), "陳大文");
        assert!(clean_speaker_name("   ").is_err());
        assert!(clean_speaker_name("a\nb").is_err());
        assert!(clean_speaker_name(&"x".repeat(61)).is_err());
        assert!(clean_speaker_name(&"字".repeat(60)).is_ok());
    }

    async fn pool_with_rows() -> sqlx::SqlitePool {
        let pool = sqlx::SqlitePool::connect("sqlite::memory:").await.unwrap();
        sqlx::query(
            "CREATE TABLE transcripts (id TEXT PRIMARY KEY, meeting_id TEXT, transcript TEXT, speaker TEXT, audio_start_time REAL)",
        )
        .execute(&pool)
        .await
        .unwrap();
        for (id, meeting, speaker, start) in [
            ("1", "m1", Some("Speaker 1"), 0.0),
            ("2", "m1", Some("Speaker 2"), 5.0),
            ("3", "m1", Some("Speaker 1"), 9.0),
            ("4", "m2", Some("Speaker 1"), 0.0),
            ("5", "m1", None, 12.0),
        ] {
            sqlx::query(
                "INSERT INTO transcripts (id, meeting_id, transcript, speaker, audio_start_time) VALUES (?, ?, '', ?, ?)",
            )
                .bind(id)
                .bind(meeting)
                .bind(speaker)
                .bind(start)
                .execute(&pool)
                .await
                .unwrap();
        }
        pool
    }

    async fn speakers(pool: &sqlx::SqlitePool) -> Vec<(String, Option<String>)> {
        sqlx::query_as("SELECT id, speaker FROM transcripts ORDER BY id")
            .fetch_all(pool)
            .await
            .unwrap()
    }

    #[tokio::test]
    async fn renaming_changes_only_that_speaker_in_that_meeting() {
        let pool = pool_with_rows().await;
        let changed = rename_speaker(&pool, "m1", "Speaker 1", "Richard")
            .await
            .unwrap();
        assert_eq!(changed, 2);
        let got = speakers(&pool).await;
        let name = |i: usize| got[i].1.as_deref();
        assert_eq!(name(0), Some("Richard"));
        assert_eq!(name(1), Some("Speaker 2"));
        assert_eq!(name(2), Some("Richard"));
        assert_eq!(name(3), Some("Speaker 1"), "other meetings are untouched");
        assert_eq!(name(4), None);
    }

    #[tokio::test]
    async fn renaming_to_an_existing_name_merges_the_speakers() {
        let pool = pool_with_rows().await;
        rename_speaker(&pool, "m1", "Speaker 2", "Speaker 1")
            .await
            .unwrap();
        let got = speakers(&pool).await;
        assert!(got[..3]
            .iter()
            .all(|(_, s)| s.as_deref() == Some("Speaker 1")));
    }

    #[tokio::test]
    async fn speakers_are_listed_in_order_of_first_appearance_with_row_counts() {
        let pool = pool_with_rows().await;
        rename_speaker(&pool, "m1", "Speaker 1", "Zoe")
            .await
            .unwrap();
        let got = meeting_speakers(&pool, "m1").await.unwrap();
        assert_eq!(
            got,
            vec![
                MeetingSpeaker {
                    name: "Zoe".into(),
                    rows: 2
                },
                MeetingSpeaker {
                    name: "Speaker 2".into(),
                    rows: 1
                },
            ]
        );
        assert!(meeting_speakers(&pool, "none").await.unwrap().is_empty());
    }
}
