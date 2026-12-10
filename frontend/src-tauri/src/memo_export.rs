//! Saving a meeting's transcript as a word-for-word memo file.
//!
//! The layout of each format lives in `memo-core`. This module gathers the
//! meeting from the database, asks where to save, and writes the file.

use std::path::PathBuf;

use log::{error, info};
use memo_core::chunking::Ms;
use memo_core::memo::{render, Memo, MemoEntry, MemoFormat, MemoOptions};
use tauri::{AppHandle, Runtime};
use tauri_plugin_dialog::DialogExt;

use crate::database::models::{MeetingModel, Transcript};
use crate::database::repositories::meeting::MeetingsRepository;
use crate::state::AppState;

/// File name used when the meeting title has no usable characters.
const FALLBACK_FILE_STEM: &str = "meeting-memo";

/// Longest file name stem offered in the save dialog, in characters.
const MAX_FILE_STEM_CHARS: usize = 80;

/// Builds the memo for a meeting from its stored transcript rows, in the
/// order given.
pub(crate) fn build_memo(meeting: &MeetingModel, transcripts: &[Transcript]) -> Memo {
    Memo {
        title: meeting.title.clone(),
        date: Some(
            meeting
                .created_at
                .0
                .with_timezone(&chrono::Local)
                .format("%Y-%m-%d")
                .to_string(),
        ),
        entries: transcripts
            .iter()
            .map(|row| MemoEntry {
                start_ms: row.audio_start_time.and_then(seconds_to_ms),
                end_ms: row.audio_end_time.and_then(seconds_to_ms),
                speaker: row.speaker.clone(),
                text: row.transcript.clone(),
            })
            .collect(),
    }
}

fn seconds_to_ms(seconds: f64) -> Option<Ms> {
    (seconds.is_finite() && seconds >= 0.0).then(|| (seconds * 1000.0).round() as Ms)
}

/// A file name for the save dialog, made from the meeting title. Characters
/// that Windows, macOS or Linux refuse in file names are replaced.
pub(crate) fn suggested_file_name(title: &str, format: MemoFormat) -> String {
    let cleaned: String = title
        .chars()
        .map(|c| match c {
            '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*' => ' ',
            c if c.is_control() => ' ',
            c => c,
        })
        .collect();
    let stem: String = cleaned
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(MAX_FILE_STEM_CHARS)
        .collect();
    // Windows also refuses names that end in a dot or a space.
    let stem = stem.trim_end_matches(['.', ' ']).trim_start();
    let stem = if stem.is_empty() {
        FALLBACK_FILE_STEM
    } else {
        stem
    };
    format!("{stem}.{}", format.extension())
}

/// Loads a meeting and all of its transcript rows in playback order.
async fn load_memo(pool: &sqlx::SqlitePool, meeting_id: &str) -> Result<Memo, String> {
    let meeting = MeetingsRepository::get_meeting_metadata(pool, meeting_id)
        .await
        .map_err(|e| format!("Could not read the meeting: {e}"))?
        .ok_or_else(|| "Meeting not found".to_string())?;
    let (transcripts, _total) =
        MeetingsRepository::get_meeting_transcripts_paginated(pool, meeting_id, i64::MAX, 0)
            .await
            .map_err(|e| format!("Could not read the transcript: {e}"))?;
    Ok(build_memo(&meeting, &transcripts))
}

/// Asks where to save a meeting's memo and writes it there.
///
/// Returns the saved path, or `None` when the person cancels the dialog.
#[tauri::command]
pub async fn export_meeting_memo_command<R: Runtime>(
    app: AppHandle<R>,
    state: tauri::State<'_, AppState>,
    meeting_id: String,
    format: MemoFormat,
    timestamps: Option<bool>,
) -> Result<Option<String>, String> {
    let memo = load_memo(state.db_manager.pool(), &meeting_id).await?;
    if memo.entries.iter().all(|e| e.text.trim().is_empty()) {
        return Err("This meeting has no transcript to export".to_string());
    }

    let file_name = suggested_file_name(&memo.title, format);
    let dialog_app = app.clone();
    let chosen = tokio::task::spawn_blocking(move || {
        dialog_app
            .dialog()
            .file()
            .set_file_name(file_name)
            .add_filter(format.label(), &[format.extension()])
            .blocking_save_file()
    })
    .await
    .map_err(|e| format!("Save dialog failed: {e}"))?;

    let Some(chosen) = chosen else {
        return Ok(None);
    };
    let path: PathBuf = chosen
        .into_path()
        .map_err(|e| format!("The chosen location cannot be used: {e}"))?;

    let options = MemoOptions {
        timestamps: timestamps.unwrap_or(true),
    };
    let rows = memo.entries.len();
    let write_path = path.clone();
    tokio::task::spawn_blocking(move || {
        std::fs::write(&write_path, render(&memo, format, &options))
    })
    .await
    .map_err(|e| format!("Saving the memo failed: {e}"))?
    .map_err(|e| {
        error!("Memo export failed: {e}");
        format!("Could not save the memo: {e}")
    })?;

    // The path and the transcript stay out of the log.
    info!("Exported memo for meeting {meeting_id}: {rows} rows as {format:?}");
    Ok(Some(path.to_string_lossy().into_owned()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::database::models::DateTimeUtc;
    use chrono::{TimeZone, Utc};

    fn meeting(title: &str) -> MeetingModel {
        let at = DateTimeUtc(Utc.with_ymd_and_hms(2026, 12, 10, 4, 0, 0).unwrap());
        MeetingModel {
            id: "meeting-1".to_string(),
            title: title.to_string(),
            created_at: at.clone(),
            updated_at: at,
            folder_path: None,
        }
    }

    fn row(text: &str, start: Option<f64>, end: Option<f64>) -> Transcript {
        Transcript {
            id: "t".to_string(),
            meeting_id: "meeting-1".to_string(),
            transcript: text.to_string(),
            timestamp: "2026-12-10T04:00:00Z".to_string(),
            summary: None,
            action_items: None,
            key_points: None,
            audio_start_time: start,
            audio_end_time: end,
            duration: None,
            speaker: None,
        }
    }

    #[test]
    fn a_memo_carries_the_title_the_local_date_and_every_row_in_order() {
        let rows = [
            row("Good morning.", Some(5.0), Some(12.3)),
            row("这个 feature 下个 sprint 再做。", Some(63.0), Some(70.0)),
            row("no times", None, None),
        ];
        let memo = build_memo(&meeting("Weekly sync"), &rows);

        assert_eq!(memo.title, "Weekly sync");
        let expected_date = Utc
            .with_ymd_and_hms(2026, 12, 10, 4, 0, 0)
            .unwrap()
            .with_timezone(&chrono::Local)
            .format("%Y-%m-%d")
            .to_string();
        assert_eq!(memo.date, Some(expected_date));
        assert_eq!(
            memo.entries,
            vec![
                MemoEntry::new(5_000, 12_300, "Good morning."),
                MemoEntry::new(63_000, 70_000, "这个 feature 下个 sprint 再做。"),
                MemoEntry {
                    text: "no times".to_string(),
                    ..MemoEntry::default()
                },
            ]
        );
    }

    #[test]
    fn times_that_make_no_sense_are_left_out() {
        let memo = build_memo(
            &meeting("t"),
            &[
                row("x", Some(-1.0), Some(f64::NAN)),
                row("y", Some(f64::INFINITY), Some(2.0)),
            ],
        );
        assert_eq!(memo.entries[0].start_ms, None);
        assert_eq!(memo.entries[0].end_ms, None);
        assert_eq!(memo.entries[1].start_ms, None);
        assert_eq!(memo.entries[1].end_ms, Some(2_000));
    }

    #[test]
    fn the_exported_text_is_the_stored_text() {
        let rows = [row("  我哋聽日再傾 budget 嘅問題。 ", Some(1.0), Some(2.0))];
        let memo = build_memo(&meeting("t"), &rows);
        let text =
            String::from_utf8(render(&memo, MemoFormat::Text, &MemoOptions::default())).unwrap();
        assert!(
            text.contains("[00:01] 我哋聽日再傾 budget 嘅問題。\n"),
            "{text}"
        );
    }

    #[test]
    fn file_names_come_from_the_title_and_the_format() {
        assert_eq!(
            suggested_file_name("Weekly sync", MemoFormat::Docx),
            "Weekly sync.docx"
        );
        assert_eq!(
            suggested_file_name("预算会议 2026", MemoFormat::Markdown),
            "预算会议 2026.md"
        );
    }

    #[test]
    fn characters_a_file_system_refuses_are_replaced() {
        assert_eq!(
            suggested_file_name("Q3: plan/review <draft>?", MemoFormat::Text),
            "Q3 plan review draft.txt"
        );
        assert_eq!(
            suggested_file_name("notes\t\n v1.", MemoFormat::Srt),
            "notes v1.srt"
        );
    }

    #[test]
    fn an_unusable_title_gets_a_plain_name_and_a_long_one_is_shortened() {
        assert_eq!(
            suggested_file_name(" ??? ", MemoFormat::Docx),
            "meeting-memo.docx"
        );
        let long = suggested_file_name(&"会".repeat(300), MemoFormat::Docx);
        assert_eq!(long.chars().count(), 80 + ".docx".len());
    }
}
