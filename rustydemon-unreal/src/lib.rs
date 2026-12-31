//! Reader for the `.pak` archives of Unreal Engine 4 games.
//!
//! A pak is read from its end.  The last bytes are a footer of a fixed
//! size, which says where the index is.  The index lists the files: see
//! [`index`] for its layout.  [`Pak`] does all of it.
//! [`Install`] opens every pak of a game at once.
//!
//! The files inside are mostly cooked packages, in two halves.
//! [`Package`] reads the header half: see [`package`].
//! An object's data opens with [`properties`], and [`Texture`] reads
//! the data of a 2D texture.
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

pub mod animation;
mod bytes;
pub mod footer;
pub mod index;
pub mod install;
pub(crate) mod key;
pub mod material;
pub mod mesh;
pub mod package;
pub mod pak;
pub mod properties;
pub mod skeleton;
pub mod texture;

pub use animation::Animation;
pub use footer::{Dialect, Footer};
pub use index::{Entry, File, IndexHeader, Region};
pub use install::{is_install, Install, InstallFile};
pub use key::Key;
pub use material::Material;
pub use mesh::SkeletalMesh;
pub use package::{file_of, Export, Import, Package};
pub use pak::Pak;
pub use properties::Property;
pub use skeleton::Skeleton;
pub use texture::{Mip, Place, Texture};

/// What can go wrong reading a pak.
#[derive(Debug, thiserror::Error)]
pub enum PakError {
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("not a pak archive")]
    NotAPak,
    #[error("no Unreal pak was found under {0}")]
    NotAnInstall(std::path::PathBuf),
    #[error("pak version {0} is not one this reader knows")]
    UnsupportedVersion(u32),
    #[error("this pak is encrypted and no key was given")]
    KeyNeeded,
    #[error("the key does not open this pak")]
    WrongKey,
    #[error("an index of {0} bytes is larger than this reader will load")]
    TooLarge(u64),
    #[error("a file's data did not unpack: {0}")]
    Decompress(String),
    #[error("this reader does not handle {0}")]
    Unsupported(String),
    #[error("pak is truncated or malformed: {0}")]
    Malformed(String),
}
