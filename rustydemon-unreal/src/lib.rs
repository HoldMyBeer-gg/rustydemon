//! Reader for the `.pak` archives of Unreal Engine 4 games.
//!
//! A pak is read from its end.  The last bytes are a footer of a fixed
//! size, which says where the index is.  The index lists the files.
//!
//! ## Footer
//!
//! ```text
//! [16]  id of the encryption key, zero for the game's one key
//! u8    1 when the index is encrypted
//! u32   magic
//! u32   version
//!       extra bytes, in some games' own layouts
//! u64   offset of the index
//! u64   size of the index
//! [20]  SHA-1 of the index
//! [32] * 5  names of the compression methods, zero padded, in the
//!           order the index numbers them from 1
//! ```
//!
//! Games change this layout.  Each known one is a [`Dialect`].

// Every number here comes from a file: no index or sum goes unchecked.
#![cfg_attr(
    not(test),
    deny(clippy::indexing_slicing, clippy::arithmetic_side_effects)
)]
#![forbid(unsafe_code)]

mod footer;
mod key;

pub use footer::{Dialect, Footer};
pub use key::Key;

/// What can go wrong reading a pak.
#[derive(Debug, thiserror::Error)]
pub enum PakError {
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("not a pak archive")]
    NotAPak,
    #[error("pak version {0} is not one this reader knows")]
    UnsupportedVersion(u32),
    #[error("pak is truncated or malformed: {0}")]
    Malformed(String),
}
