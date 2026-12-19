// Not yet moved to checked indexing and arithmetic.
#![allow(clippy::indexing_slicing, clippy::arithmetic_side_effects)]

use std::collections::HashMap;

use crate::{
    error::CascError,
    jenkins96::file_data_id_hash,
    types::{ContentFlags, LocaleFlags, Md5Hash, RootEntry},
};

use super::RootHandler;

const MFST_MAGIC: u32 = 0x4D46_5354; // 'MFST'

/// Root manifest handler for World of Warcraft (all supported manifest versions).
///
/// Parses MFST v0, v1, and v2 as well as the older flat format.
/// Maps FileDataId → Jenkins96 hash → [`RootEntry`].
///
/// The flat `entries_by_hash` map is the foundation of the global search: it
/// contains *every* file in the manifest, even those without a known filename.
pub struct WowRootHandler {
    /// hash → list of RootEntry (one per locale/content-flag variant).
    entries_by_hash: HashMap<u64, Vec<RootEntry>>,
    /// FileDataId → Jenkins96 hash.
    fdid_to_hash: HashMap<u32, u64>,
    /// Jenkins96 hash → FileDataId (reverse).
    hash_to_fdid: HashMap<u64, u32>,
}

impl WowRootHandler {
    /// Parse a BLTE-decoded root file.
    pub fn parse(data: &[u8]) -> Result<Self, CascError> {
        if data.len() < 4 {
            return Err(CascError::InvalidData("root file too short".into()));
        }

        let magic = u32::from_le_bytes(data[..4].try_into().unwrap());
        let is_mfst = magic == MFST_MAGIC;

        // Determine header size and manifest version.
        let (header_size, version) = if is_mfst {
            if data.len() < 12 {
                return Err(CascError::InvalidData("MFST root truncated".into()));
            }
            let hsz = u32::from_le_bytes(data[4..8].try_into().unwrap()) as usize;
            let ver = u32::from_le_bytes(data[8..12].try_into().unwrap());
            if hsz == 0x18 && (ver == 1 || ver == 2) {
                (hsz, ver)
            } else {
                // Version 0: headerSize field actually holds numFilesTotal.
                (12, 0)
            }
        } else {
            (0, u32::MAX) // old flat format
        };

        let mut handler = WowRootHandler {
            entries_by_hash: HashMap::new(),
            fdid_to_hash: HashMap::new(),
            hash_to_fdid: HashMap::new(),
        };

        // Flat (pre-MFST) format: fixed 28-byte records.
        if !is_mfst {
            handler.parse_flat(data)?;
            return Ok(handler);
        }

        // MFST format: variable-length blocks.
        handler.parse_mfst(data, header_size, version)?;

        Ok(handler)
    }

    // ── Flat (pre-MFST) format ────────────────────────────────────────────────
    //
    // Each record: cKey(16) + nameHash(8) + fileDataId(4) = 28 bytes.
    // (Some older clients use a slightly different layout; this handles the
    //  most common variant.)

    fn parse_flat(&mut self, data: &[u8]) -> Result<(), CascError> {
        let record_size = 28usize;
        if !data.len().is_multiple_of(record_size) {
            return Err(CascError::InvalidData(
                "flat root: length is not a multiple of 28".into(),
            ));
        }

        let mut off = 0usize;
        while off + record_size <= data.len() {
            let mut ck = [0u8; 16];
            ck.copy_from_slice(&data[off..off + 16]);

            let hash = u64::from_le_bytes(data[off + 16..off + 24].try_into().unwrap());

            let entry = RootEntry {
                ckey: Md5Hash(ck),
                locale: LocaleFlags::ALL_WOW,
                content: ContentFlags::NONE,
            };

            self.entries_by_hash.entry(hash).or_default().push(entry);
            off += record_size;
        }

        Ok(())
    }

    // ── MFST v0 / v1 / v2 format ─────────────────────────────────────────────

    fn parse_mfst(
        &mut self,
        data: &[u8],
        header_size: usize,
        version: u32,
    ) -> Result<(), CascError> {
        if data.len() < header_size {
            return Err(CascError::InvalidData("MFST root: truncated header".into()));
        }

        let mut off = header_size;

        while off < data.len() {
            // Each block starts with a count + flags: 12 bytes, or 16 and
            // an optional byte in version 2.
            let block_header = if version == 2 { 16 } else { 12 };
            if off + block_header > data.len() {
                break;
            }

            let count = u32::from_le_bytes(data[off..off + 4].try_into().unwrap()) as usize;
            off += 4;

            let (locale, content) = match version {
                0 | 1 => {
                    let content_raw = u32::from_le_bytes(data[off..off + 4].try_into().unwrap());
                    let locale_raw = u32::from_le_bytes(data[off + 4..off + 8].try_into().unwrap());
                    off += 8;
                    (
                        LocaleFlags::from_bits_truncate(locale_raw),
                        ContentFlags::from_bits_truncate(content_raw),
                    )
                }
                2 => {
                    let locale_raw = u32::from_le_bytes(data[off..off + 4].try_into().unwrap());
                    let content1 = u32::from_le_bytes(data[off + 4..off + 8].try_into().unwrap());
                    let content2 = u32::from_le_bytes(data[off + 8..off + 12].try_into().unwrap());
                    let content3 = if off + 12 < data.len() {
                        data[off + 12]
                    } else {
                        0
                    };
                    off += 13;
                    (
                        LocaleFlags::from_bits_truncate(locale_raw),
                        ContentFlags::from_bits_truncate(
                            content1 | content2 | ((content3 as u32) << 17),
                        ),
                    )
                }
                _ => {
                    // Unknown version: skip.
                    break;
                }
            };

            if locale.is_empty() {
                return Err(CascError::InvalidData(
                    "MFST block has LocaleFlags::NONE".into(),
                ));
            }

            // FileDataId deltas (count × i32).
            let fdid_bytes = count * 4;
            if off + fdid_bytes > data.len() {
                break;
            }

            let past_an_id =
                || CascError::InvalidData("MFST file ids add up past what an id holds".into());
            let mut file_data_ids = Vec::with_capacity(count);
            let mut fdid_acc = 0i32;
            for i in 0..count {
                let delta =
                    i32::from_le_bytes(data[off + i * 4..off + i * 4 + 4].try_into().unwrap());
                let id = fdid_acc.checked_add(delta).ok_or_else(past_an_id)?;
                file_data_ids.push(id as u32);
                // The next file's step is counted from the id after this one.
                fdid_acc = match id.checked_add(1) {
                    Some(next) => next,
                    None if i + 1 == count => id,
                    None => return Err(past_an_id()),
                };
            }
            off += fdid_bytes;

            // CKeys (count × 16 bytes).
            let ckey_bytes = count * 16;
            if off + ckey_bytes > data.len() {
                break;
            }

            let mut ckeys = Vec::with_capacity(count);
            for i in 0..count {
                let mut ck = [0u8; 16];
                ck.copy_from_slice(&data[off + i * 16..off + i * 16 + 16]);
                ckeys.push(Md5Hash(ck));
            }
            off += ckey_bytes;

            // Name hashes (count × 8 bytes), absent when NoNameHash is set.
            let has_name_hashes = !content.contains(ContentFlags::NO_NAME_HASH);
            let mut name_hashes: Option<Vec<u64>> = None;

            if has_name_hashes {
                let hash_bytes = count * 8;
                if off + hash_bytes > data.len() {
                    break;
                }

                let mut hashes = Vec::with_capacity(count);
                for i in 0..count {
                    hashes.push(u64::from_le_bytes(
                        data[off + i * 8..off + i * 8 + 8].try_into().unwrap(),
                    ));
                }
                off += hash_bytes;
                name_hashes = Some(hashes);
            }

            // Insert into maps.
            for i in 0..count {
                let fdid = file_data_ids[i];
                let hash = match &name_hashes {
                    Some(h) => h[i],
                    None => file_data_id_hash(fdid),
                };

                let entry = RootEntry {
                    ckey: ckeys[i],
                    locale,
                    content,
                };

                self.entries_by_hash.entry(hash).or_default().push(entry);
                self.fdid_to_hash.entry(fdid).or_insert(hash);
                self.hash_to_fdid.entry(hash).or_insert(fdid);
            }
        }

        Ok(())
    }
}

impl RootHandler for WowRootHandler {
    fn count(&self) -> usize {
        self.entries_by_hash.len()
    }

    fn get_all_entries(&self, hash: u64) -> &[RootEntry] {
        self.entries_by_hash
            .get(&hash)
            .map_or(&[], std::vec::Vec::as_slice)
    }

    fn all_entries(&self) -> Box<dyn Iterator<Item = (u64, &RootEntry)> + '_> {
        Box::new(
            self.entries_by_hash
                .iter()
                .flat_map(|(&h, v)| v.iter().map(move |e| (h, e))),
        )
    }

    fn hash_for_file_data_id(&self, id: u32) -> Option<u64> {
        self.fdid_to_hash.get(&id).copied()
    }

    fn fdid_hash_map(&self) -> HashMap<u32, u64> {
        self.fdid_to_hash.clone()
    }

    fn type_name(&self) -> &'static str {
        "MFST (WoW)"
    }

    fn file_data_id_for_hash(&self, hash: u64) -> Option<u32> {
        self.hash_to_fdid.get(&hash).copied()
    }
}

#[cfg(test)]
mod hostile_tests {
    use super::*;

    #[test]
    fn a_v2_block_header_cut_short_is_not_read_past_the_end() {
        let mut data = MFST_MAGIC.to_le_bytes().to_vec();
        data.extend_from_slice(&0x18u32.to_le_bytes());
        data.extend_from_slice(&2u32.to_le_bytes());
        data.resize(0x18, 0);
        for cut in 12..17 {
            let mut root = data.clone();
            root.extend_from_slice(&[1, 0, 0, 0]);
            root.resize(0x18 + cut, 0);
            let _ = WowRootHandler::parse(&root);
        }
    }

    /// Found by the `root_wow` fuzz target. File ids are kept as steps
    /// from the one before, and the sum used to be made unchecked.
    #[test]
    fn file_id_steps_that_add_up_past_what_an_id_holds_are_an_error() {
        let mut root = MFST_MAGIC.to_le_bytes().to_vec();
        root.extend_from_slice(&0u32.to_le_bytes()); // version 0: a file count
        root.extend_from_slice(&0u32.to_le_bytes());
        root.extend_from_slice(&2u32.to_le_bytes()); // two files in the block
        root.extend_from_slice(&0u32.to_le_bytes()); // content flags
        root.extend_from_slice(&LocaleFlags::EN_US.bits().to_le_bytes());
        root.extend_from_slice(&i32::MAX.to_le_bytes());
        root.extend_from_slice(&1i32.to_le_bytes());
        root.resize(root.len() + 2 * 16 + 2 * 8, 0);
        assert!(matches!(
            WowRootHandler::parse(&root),
            Err(CascError::InvalidData(_))
        ));
    }
}
