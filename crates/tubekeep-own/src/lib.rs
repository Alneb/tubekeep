//! The user's own videos (docs/MANUAL.md): files that did not come through yt-dlp, taken into the library.
//!
//! - [`guess`] and [`plan`]: what the names in a folder say (no file is opened);
//! - [`take`]: one planned video into the library, its original untouched until it is there;
//! - [`folder`]: the library's visible "Add videos here" folder, looked at again and again;
//! - [`upload`]: the same from a browser, in pieces;
//! - [`edit`]: title, date, description, picture and channel changed afterwards.
//!
//! The server and the command line are thin callers of these.

pub mod edit;
pub mod folder;
pub mod guess;
pub mod media;
pub mod plan;
pub mod take;
pub mod upload;

pub use plan::{Found, Left, Plan, Planned, plan};
pub use take::{After, Channel, Looked, Shelf, TakeError, Taken, Wish};

/// 64 bits that are not guessed or repeated in practice, from the operating system's randomness behind
/// `RandomState` (ids need no more; nothing secret is made here).
pub(crate) fn random() -> u64 {
    use std::hash::{BuildHasher, Hasher};
    let mut h = std::collections::hash_map::RandomState::new().build_hasher();
    h.write_i128(jiff::Timestamp::now().as_nanosecond());
    h.write_u32(std::process::id());
    h.finish()
}

#[cfg(test)]
mod tests;
