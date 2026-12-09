//! Writes one small mixed-language memo in every format.
//!
//! ```sh
//! cargo run -p memo-core --example memo_demo -- /tmp/memo-demo
//! ```
//! Open the files to see what each format looks like.

use std::{env, fs, path::PathBuf};

use memo_core::memo::{render, Memo, MemoEntry, MemoFormat, MemoOptions};

fn main() -> std::io::Result<()> {
    let dir = PathBuf::from(
        env::args()
            .nth(1)
            .unwrap_or_else(|| "memo-demo".to_string()),
    );
    fs::create_dir_all(&dir)?;

    let memo = Memo {
        title: "Weekly sync (demo)".to_string(),
        date: Some("2026-12-10".to_string()),
        entries: vec![
            MemoEntry::new(
                5_000,
                12_300,
                "Good morning everyone. Let's start with the Q3 numbers.",
            ),
            MemoEntry::new(
                63_000,
                70_000,
                "这个 feature 我们下个 sprint 再做，因为 backend 还没 ready。",
            ),
            MemoEntry::new(
                81_000,
                95_250,
                "我哋聽日再傾 budget 嘅問題，R&D 嗰邊 < 10% 就 OK。",
            ),
            MemoEntry::new(
                3_605_000,
                3_611_000,
                "Any other business? No? Thank you all.",
            ),
        ],
    };

    for format in MemoFormat::ALL {
        let path = dir.join(format!("memo.{}", format.extension()));
        fs::write(&path, render(&memo, format, &MemoOptions::default()))?;
        println!("{:<14} {}", format.label(), path.display());
    }
    Ok(())
}
