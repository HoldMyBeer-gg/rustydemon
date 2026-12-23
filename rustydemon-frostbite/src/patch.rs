//! Patches: a second set of archives laid over the install's own.
//!
//! A patch is a folder under the install's `Update` folder with the same
//! shape as the install's `Data`: its own `cas.cat`, archives and
//! superbundles.  Its superbundle tables mark each bundle `base` (not
//! changed; the listing is in the install's own superbundle) or `delta`
//! (listed in the patch's superbundle).  A listed entry is one of:
//!
//! ```text
//! casPatchType absent   the payload named by sha1, wherever it is kept
//! casPatchType 1        the same; the payload is new with the patch
//! casPatchType 2        the payload named by baseSha1 with the change
//!                       named by deltaSha1 laid over it; sha1 names the
//!                       result and need not be in any catalogue
//! ```

use std::{
    fs,
    path::{Path, PathBuf},
};

use crate::{malformed, unpack_block, Cursor, Result, MAX_PAYLOAD};

/// The `Data` folder of the patch the game would load, if the install
/// has one.
///
/// Each folder under `Update` says what it is in `package.mft`, a few
/// lines of text.  A patch has the line `Name patch`; of several, the
/// highest `Version` is the one loaded.  A mod manager makes its merged
/// patch this way: a copy of the patch with the version raised by one.
/// Extra content carries other names, and some keeps the file scrambled;
/// both are passed over.
pub fn patch_data_dir(root: &Path) -> Option<PathBuf> {
    let mut best: Option<(u64, PathBuf)> = None;
    for entry in fs::read_dir(root.join("Update")).ok()?.flatten() {
        let Ok(text) = fs::read_to_string(entry.path().join("package.mft")) else {
            continue;
        };
        let mut is_patch = false;
        let mut version = 0;
        for line in text.lines() {
            match line.trim().split_once(' ') {
                Some(("Name", name)) => is_patch = name.trim() == "patch",
                Some(("Version", n)) => version = n.trim().parse().unwrap_or(0),
                _ => {}
            }
        }
        let data = entry.path().join("Data");
        if !is_patch || !data.join("cas.cat").is_file() {
            continue;
        }
        if best.as_ref().is_none_or(|(v, _)| version > *v) {
            best = Some((version, data));
        }
    }
    best.map(|(_, data)| data)
}

/// Lay a change over a base payload, giving the patched payload unpacked.
///
/// Both come as their archives keep them: `base` a run of packed blocks,
/// `delta` a run of steps that walk those blocks in order.
///
/// ```text
/// step:
///   u32 BE  kind in the top four bits, a count in the rest
///
///   kind 0  copy `count` base blocks
///   kind 1  one base block with `count` stretches swapped, each:
///             u16 BE  where in the block the stretch starts
///             u16 BE  how many of the block's bytes it drops
///             ...     one packed block to put there
///   kind 2  one base block edited by `count` bytes of loose edits:
///             u16 BE  size of the edited block, less one
///           then, until `count` bytes are used, each:
///             u16 BE  where in the block the edit starts
///             u8      how many of the block's bytes it drops
///             u8      how many bytes it adds
///             ...     the added bytes
///   kind 3  add `count` packed blocks from the change
///   kind 4  pass over `count` base blocks
/// ```
///
/// What an edited block's swaps and edits leave untouched is kept.
pub fn apply_delta(base: &[u8], delta: &[u8]) -> Result<Vec<u8>> {
    apply_delta_up_to(base, delta, MAX_PAYLOAD)
}

/// [`apply_delta`], refusing a payload that comes to more than `limit`.
pub(crate) fn apply_delta_up_to(base: &[u8], delta: &[u8], limit: usize) -> Result<Vec<u8>> {
    let mut out = Vec::new();
    let mut b = Cursor { data: base, at: 0 };
    let mut d = Cursor { data: delta, at: 0 };
    let mut block = Vec::new();
    while d.at < delta.len() {
        let at = d.at;
        let step = u32::from_be_bytes(d.array()?);
        let count = (step & 0x0FFF_FFFF) as usize;
        match step >> 28 {
            0 => {
                for _ in 0..count {
                    unpack_block(&mut b, &mut out, limit)?;
                }
            }
            1 => {
                block.clear();
                unpack_block(&mut b, &mut block, limit)?;
                let mut from = 0;
                for _ in 0..count {
                    let start = usize::from(u16::from_be_bytes(d.array()?));
                    let dropped = usize::from(u16::from_be_bytes(d.array()?));
                    out.extend_from_slice(stretch(&block, from, start, at)?);
                    unpack_block(&mut d, &mut out, limit)?;
                    from = start + dropped;
                }
                out.extend_from_slice(stretch(&block, from, block.len(), at)?);
            }
            2 => {
                block.clear();
                unpack_block(&mut b, &mut block, limit)?;
                let size = usize::from(u16::from_be_bytes(d.array()?)) + 1;
                let before = out.len();
                let mut edits = Cursor {
                    data: d.take(count)?,
                    at: 0,
                };
                let mut from = 0;
                while edits.at < count {
                    let start = usize::from(u16::from_be_bytes(edits.array()?));
                    let dropped = usize::from(edits.byte()?);
                    let added = usize::from(edits.byte()?);
                    out.extend_from_slice(stretch(&block, from, start, at)?);
                    out.extend_from_slice(edits.take(added)?);
                    from = start + dropped;
                }
                out.extend_from_slice(stretch(&block, from, block.len(), at)?);
                if out.len() - before != size {
                    return malformed(format!("edited block at {at} is not the size it says"));
                }
            }
            3 => {
                for _ in 0..count {
                    unpack_block(&mut d, &mut out, limit)?;
                }
            }
            4 => {
                for _ in 0..count {
                    block.clear();
                    unpack_block(&mut b, &mut block, limit)?;
                }
            }
            other => return malformed(format!("unknown patch step {other} at {at}")),
        }
        // What a step keeps of a base block is added without unpacking
        // onto the payload, so the limit is checked here as well.
        if out.len() > limit {
            return malformed(format!(
                "patch step at {at} takes the payload past {limit} bytes"
            ));
        }
    }
    Ok(out)
}

/// `block[from..to]`, or an error naming the step that asked for it.
fn stretch(block: &[u8], from: usize, to: usize, step_at: usize) -> Result<&[u8]> {
    match block.get(from..to) {
        Some(part) => Ok(part),
        None => malformed(format!(
            "patch step at {step_at} wants bytes {from} to {to} of a block of {}",
            block.len()
        )),
    }
}
