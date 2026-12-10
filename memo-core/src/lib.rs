//! Engine-independent building blocks for turning a long recording into a
//! word-for-word memo.
//!
//! Nothing in this crate touches audio devices, models or the UI, so every
//! piece can be unit tested on any machine:
//!
//! - [`chunking`] decides where a recording is cut into pieces for the speech
//!   model. Three interchangeable planners are provided so they can be
//!   compared on the same audio.
//! - [`stitch`] joins the text of two pieces that share a few seconds of
//!   audio, removing the repeated words.
//! - [`assemble`] turns the text of each piece into transcript rows, using
//!   [`stitch`] where two pieces overlap.
//! - [`memo`] writes the finished transcript as a word-for-word memo:
//!   Markdown, plain text, SRT subtitles or a Word document.
//! - [`memory`] estimates how much memory a given piece length needs.
//! - [`speakers`] cuts the recording at changes of speaker, so every piece
//!   (and so every transcript row) belongs to one person.

pub mod assemble;
pub mod chunking;
pub mod memo;
pub mod memory;
pub mod speakers;
pub mod stitch;
