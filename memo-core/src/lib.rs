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
//! - [`memory`] estimates how much memory a given piece length needs.

pub mod chunking;
pub mod memory;
pub mod stitch;
