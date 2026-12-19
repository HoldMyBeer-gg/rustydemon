//! Entries for the fuzz targets in `fuzz/` to the readers that have no
//! public one of their own, because in use they are reached through an
//! open install.
//!
//! Each takes bytes as a file would give them and throws the result away:
//! the only thing under test is that the reader comes back, with a value
//! or an error, whatever the bytes are.

use std::path::Path;

use crate::error::CascError;
use crate::local_index::LocalIndexHandler;
use crate::root::tvfs::{FileOpener, TvfsRootHandler};
use crate::types::Md5Hash;

/// Hands the same bytes back for every key, so a root that names a
/// sub-directory finds itself there.
struct OneFile<'a>(&'a [u8]);

impl FileOpener for OneFile<'_> {
    fn open_by_ekey(&self, _ekey: &Md5Hash) -> Result<Vec<u8>, CascError> {
        Ok(self.0.to_vec())
    }

    fn ckey_for_ekey(&self, _ekey: &Md5Hash) -> Option<Md5Hash> {
        None
    }

    fn best_ekey(&self, ckey: &Md5Hash) -> Option<Md5Hash> {
        Some(*ckey)
    }
}

/// A TVFS root, with two keys known as sub-directories that a root can name.
pub fn tvfs(data: &[u8]) {
    let root = Md5Hash([0; 16]);
    let subs = [
        (Md5Hash([1; 16]), Md5Hash([1; 16])),
        (Md5Hash([2; 16]), Md5Hash([2; 16])),
    ];
    let _ = TvfsRootHandler::load(&root, &subs, &OneFile(data));
}

/// A loose blob from a static container: BLTE, zlib or plain.
pub fn static_blob(data: &[u8]) {
    let _ = crate::static_container::decode_blob(data, &Md5Hash([0; 16]));
}

/// A local `.idx` file.
pub fn local_index(data: &[u8]) {
    let _ = LocalIndexHandler::empty(Path::new("")).parse_index_from(data, 0);
}
