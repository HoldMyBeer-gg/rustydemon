//! Patches: the change format, which folder is the patch, and an install
//! read with its patch laid over it.

use std::fs;

use crate::fixture::*;
use crate::patch::{apply_delta, apply_delta_up_to, patch_data_dir};
use crate::{unpack_blocks, Archive};

// ── Blocks a patch uses that the base game does not ──────────────────────────

#[test]
fn an_lz4_block_unpacks() {
    // Four literals "abcd", then a match of eight from four back, then the
    // closing literals "xyz".
    let packed = [
        0x44, b'a', b'b', b'c', b'd', 0x04, 0x00, 0x30, b'x', b'y', b'z',
    ];
    let out = unpack_blocks(&lz4_block(15, &packed)).unwrap();
    assert_eq!(out, b"abcdabcdabcdxyz");
}

#[test]
fn an_lz4_block_with_long_counts_unpacks() {
    // Twenty literals (15 + 5), then a match of 4 + 15 + 3 from one back.
    let mut packed = vec![0xFF, 5];
    packed.extend([b'q'; 20]);
    packed.extend([0x01, 0x00, 3, 0x00]);
    let out = unpack_blocks(&lz4_block(42, &packed)).unwrap();
    assert_eq!(out, [b'q'; 42]);
}

#[test]
fn an_lz4_block_of_the_wrong_size_is_an_error() {
    let packed = [0x30, b'a', b'b', b'c'];
    let err = unpack_blocks(&lz4_block(9, &packed)).unwrap_err();
    assert!(err.to_string().contains("lz4"), "{err}");
}

#[test]
fn an_lz4_match_reaching_before_the_start_is_an_error_not_a_panic() {
    let packed = [0x10, b'a', 0x09, 0x00, 0x00];
    assert!(unpack_blocks(&lz4_block(6, &packed)).is_err());
}

#[test]
fn an_lz4_block_bigger_than_any_block_is_an_error() {
    // One literal, then a match that copies it 69,999 times: the count is
    // 15, then 274 bytes of 255 and one of 110, and four more.
    let mut packed = vec![0x1F, b'a', 0x01, 0x00];
    packed.extend([255; 274]);
    packed.push(110);
    assert!(unpack_blocks(&lz4_block(70_000, &packed)).is_err());
}

#[test]
fn a_stored_block_with_no_stored_size_is_as_long_as_it_unpacks_to() {
    let mut raw = raw_block_unsized(b"whole block");
    raw.extend(raw_block(b" then more"));
    assert_eq!(unpack_blocks(&raw).unwrap(), b"whole block then more");
}

// ── A change laid over a base payload ────────────────────────────────────────

fn base() -> Vec<u8> {
    let mut b = raw_block(b"0123456789");
    b.extend(zlib_block(b"ABCDEFGHIJ"));
    b.extend(raw_block(b"tail"));
    b
}

#[test]
fn step_0_copies_base_blocks() {
    let out = apply_delta(&base(), &delta_step(0, 3)).unwrap();
    assert_eq!(out, b"0123456789ABCDEFGHIJtail");
}

#[test]
fn step_1_swaps_stretches_of_a_base_block_for_new_blocks() {
    // In "0123456789": at 2 drop three and put "xx"; at 8 drop none, put "y".
    let mut delta = delta_step(1, 2);
    delta.extend([0, 2, 0, 3]);
    delta.extend(raw_block(b"xx"));
    delta.extend([0, 8, 0, 0]);
    delta.extend(zlib_block(b"y"));
    let out = apply_delta(&base(), &delta).unwrap();
    assert_eq!(out, b"01xx567y89");
}

#[test]
fn step_2_swaps_stretches_of_a_base_block_for_loose_bytes() {
    // In "0123456789": at 1 drop two and add "ab"; at 9 drop one, add none.
    let edits = [0, 1, 2, 2, b'a', b'b', 0, 9, 1, 0];
    let mut delta = delta_step(2, edits.len() as u32);
    delta.extend(8u16.to_be_bytes()); // the result is nine bytes, written less one
    delta.extend(edits);
    let out = apply_delta(&base(), &delta).unwrap();
    assert_eq!(out, b"0ab345678");
}

#[test]
fn step_3_adds_new_blocks_and_step_4_drops_base_blocks() {
    let mut delta = delta_step(3, 1);
    delta.extend(raw_block(b"new "));
    delta.extend(delta_step(4, 2));
    delta.extend(delta_step(0, 1));
    let out = apply_delta(&base(), &delta).unwrap();
    assert_eq!(out, b"new tail");
}

#[test]
fn an_unknown_step_is_an_error() {
    let err = apply_delta(&base(), &delta_step(7, 1)).unwrap_err();
    assert!(err.to_string().contains("step"), "{err}");
}

#[test]
fn a_change_that_asks_for_more_base_than_there_is_is_an_error_not_a_panic() {
    assert!(apply_delta(&base(), &delta_step(0, 4)).is_err());
    let mut delta = delta_step(1, 1);
    delta.extend([0, 200, 0, 3]);
    delta.extend(raw_block(b"x"));
    assert!(apply_delta(&base(), &delta).is_err());
    assert!(apply_delta(&base(), &[0x20, 0, 0, 9, 0]).is_err());
}

/// A step that takes one base block whole adds to the payload without
/// unpacking onto it, so the limit is kept there too.
#[test]
fn a_change_that_grows_past_the_payload_limit_is_an_error() {
    let base = zero_block(0x1_0000).repeat(4);
    let delta = delta_step(1, 0).repeat(4);
    assert_eq!(
        apply_delta_up_to(&base, &delta, 0x4_0000).unwrap().len(),
        0x4_0000
    );
    assert!(apply_delta_up_to(&base, &delta, 0x3_FFFF).is_err());
}

// ── Which folder is the patch ────────────────────────────────────────────────

#[test]
fn an_install_without_updates_has_no_patch() {
    let install = install("patch-none");
    assert_eq!(patch_data_dir(&install.root), None);
}

#[test]
fn the_patch_with_the_highest_version_is_the_one_read() {
    let install = install("patch-pick");
    add_patch(&install, "Patch", 12, b"twelve");
    add_patch(&install, "Patch_ModManagerMerge", 13, b"thirteen");
    add_patch(&install, "Older", 9, b"nine");
    let want = install
        .root
        .join("Update")
        .join("Patch_ModManagerMerge")
        .join("Data");
    assert_eq!(patch_data_dir(&install.root), Some(want));
}

#[test]
fn a_folder_that_is_not_a_patch_is_passed_over() {
    let install = install("patch-notpatch");
    add_patch(&install, "Patch", 12, b"twelve");
    let update = install.root.join("Update");
    // Extra content names itself, and has no version to outrank the patch.
    let dlc = update.join("DeluxeContent");
    fs::create_dir_all(&dlc).unwrap();
    fs::write(
        dlc.join("package.mft"),
        "Name DeluxeContent\nHasContent\nVersion 99\n",
    )
    .unwrap();
    // Some content keeps this file scrambled.
    let locked = update.join("Locked");
    fs::create_dir_all(&locked).unwrap();
    fs::write(locked.join("package.mft"), [0x35, 0x4F, 0xFF, 0x00, 0x9A]).unwrap();
    // A patch in name with no data beside it.
    let hollow = update.join("Hollow");
    fs::create_dir_all(&hollow).unwrap();
    fs::write(hollow.join("package.mft"), "Name patch\nVersion 50\n").unwrap();
    assert_eq!(
        patch_data_dir(&install.root),
        Some(update.join("Patch").join("Data"))
    );
}

// ── An install read with its patch ───────────────────────────────────────────

#[test]
fn what_the_patch_replaces_reads_as_the_patch_has_it() {
    let install = install("patch-replace");
    add_patch(&install, "Patch", 12, b"the patched staff");
    let archive = Archive::open(&install.root).unwrap();
    assert_eq!(
        archive.read_ebx("da3/props/staff").unwrap(),
        b"the patched staff"
    );
}

#[test]
fn what_the_patch_changes_reads_as_the_base_with_the_change_laid_over() {
    let install = install("patch-delta");
    add_patch(&install, "Patch", 12, b"x");
    let archive = Archive::open(&install.root).unwrap();
    let mut want = WAND_PREFIX.to_vec();
    want.extend(ebx_material());
    assert_eq!(archive.read_ebx("da3/props/wand").unwrap(), want);
    // By its hash too, which is how a file listing reaches it.
    assert_eq!(archive.read_payload(&SHA_WAND).unwrap(), want);
}

#[test]
fn what_only_the_patch_has_is_listed_and_reads() {
    let install = install("patch-new");
    add_patch(&install, "Patch", 12, b"x");
    let archive = Archive::open(&install.root).unwrap();
    assert_eq!(
        archive.read_res("da3/props/orb_mesh", MESH_SET).unwrap(),
        b"orb"
    );
    assert!(archive
        .files()
        .iter()
        .any(|f| f.path == "da3/props/orb_mesh.MeshSet"));
    assert!(archive
        .files()
        .iter()
        .any(|f| f.path == "da3/props/wand.ebx"));
}

#[test]
fn what_the_patch_leaves_alone_still_reads_from_the_base() {
    let install = install("patch-base");
    add_patch(&install, "Patch", 12, b"x");
    let archive = Archive::open(&install.root).unwrap();
    assert_eq!(
        archive.read_res("da3/props/staff_mesh", MESH_SET).unwrap(),
        b"mesh set"
    );
    assert_eq!(archive.read_chunk(&GUID_LOOSE).unwrap(), b"loose chunk");
}

#[test]
fn of_two_patches_the_higher_version_is_laid_over_the_install() {
    let install = install("patch-two");
    add_patch(&install, "Patch", 12, b"twelve");
    add_patch(&install, "Patch_ModManagerMerge", 13, b"thirteen");
    let archive = Archive::open(&install.root).unwrap();
    assert_eq!(archive.read_ebx("da3/props/staff").unwrap(), b"thirteen");
}

#[test]
fn an_asset_changed_by_the_patch_is_found_by_its_id() {
    let install = install("patch-guid");
    add_patch(&install, "Patch", 12, &ebx_material());
    let archive = Archive::open(&install.root).unwrap();
    // Staff (whole, from the patch) and wand (base plus change, which no
    // longer starts as a description) both exist; the id belongs to staff.
    assert_eq!(archive.ebx_name(&EBX_FILE), Some("da3/props/staff"));
}

#[test]
fn an_archive_says_which_patch_it_reads() {
    let install = install("patch-says");
    assert_eq!(Archive::open(&install.root).unwrap().patch_dir(), None);
    add_patch(&install, "Patch", 12, b"x");
    let archive = Archive::open(&install.root).unwrap();
    let want = install.root.join("Update").join("Patch").join("Data");
    assert_eq!(archive.patch_dir(), Some(want.as_path()));
}
