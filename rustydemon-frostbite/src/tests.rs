use std::fs;

use super::*;
use crate::fixture::*;

// ── Values ───────────────────────────────────────────────────────────────────

#[test]
fn a_nested_object_parses() {
    let bytes = encode(&V::Obj(vec![
        ("name", V::Str("staff")),
        ("size", V::Long(1 << 40)),
        ("flag", V::Bool(true)),
        ("items", V::List(vec![V::Int(-3), V::Int(4)])),
    ]));
    let v = parse_db(&bytes).unwrap();
    assert_eq!(v.get("name").and_then(Value::as_str), Some("staff"));
    assert_eq!(v.get("size").and_then(Value::as_i64), Some(1 << 40));
    assert_eq!(v.get("flag").and_then(Value::as_bool), Some(true));
    let items = v.get("items").and_then(Value::as_list).unwrap();
    assert_eq!(items.len(), 2);
    assert_eq!(items[0].as_i64(), Some(-3));
    assert!(v.get("missing").is_none());
}

#[test]
fn a_long_string_uses_a_two_byte_length() {
    let long: &'static str = Box::leak("s".repeat(300).into_boxed_str());
    let v = parse_db(&encode(&V::Obj(vec![("n", V::Str(long))]))).unwrap();
    assert_eq!(v.get("n").and_then(Value::as_str).map(str::len), Some(300));
}

#[test]
fn an_unknown_value_type_is_an_error_not_a_panic() {
    let err = parse_db(&[0x82, 0x04, 0x19, b'a', 0x00, 0x00]).unwrap_err();
    assert!(err.to_string().contains("0x19"), "{err}");
}

#[test]
fn a_truncated_value_is_an_error_not_a_panic() {
    let mut bytes = encode(&V::Obj(vec![("name", V::Str("staff"))]));
    bytes.truncate(bytes.len() - 3);
    assert!(parse_db(&bytes).is_err());
}

/// A value that ran past the list or object it is in used to be read a
/// second time, by whatever held that list.
#[test]
fn a_value_that_runs_past_what_holds_it_is_an_error() {
    // A list of two bytes whose one child is a list of three.
    let list_in_list = [0x81, 0x07, 0x81, 0x02, 0x81, 0x03, 0x86, 0x01, 0x00];
    assert!(parse_db(&list_in_list).is_err());
    // A list of three bytes holding a string of five.
    let string_in_list = [0x81, 0x03, 0x87, 0x05, b'a', b'b', b'c', b'd', 0x00];
    assert!(parse_db(&string_in_list).is_err());
    // An object of five bytes whose field "n" is a blob of six.
    let blob_in_object = [0x82, 0x05, 0x13, b'n', 0x00, 0x06, 1, 2, 3, 4, 5, 6];
    assert!(parse_db(&blob_in_object).is_err());
}

// ── Table of contents wrapper ────────────────────────────────────────────────

#[test]
fn a_toc_with_an_empty_key_is_read_as_it_is() {
    let raw = signed_toc(b"plain body", None);
    assert_eq!(&*toc_body(&raw).unwrap(), b"plain body");
}

#[test]
fn a_toc_with_a_key_is_unscrambled() {
    let mut key = [0u8; 260];
    for (i, k) in key.iter_mut().enumerate() {
        *k = (i * 7 + 1) as u8;
    }
    let body: Vec<u8> = (0..600).map(|i| (i % 251) as u8).collect();
    let raw = signed_toc(&body, Some(&key));
    assert_eq!(&*toc_body(&raw).unwrap(), &body[..]);
}

#[test]
fn a_toc_without_the_signature_header_is_read_whole() {
    let bytes = encode(&V::Obj(vec![("cas", V::Bool(true))]));
    assert_eq!(&*toc_body(&bytes).unwrap(), &bytes[..]);
}

// ── Catalogue and blocks ─────────────────────────────────────────────────────

#[test]
fn a_catalogue_without_its_magic_is_refused() {
    assert!(matches!(
        parse_cat(b"NotACatalogue!!!"),
        Err(FrostbiteError::Malformed(_))
    ));
}

#[test]
fn blocks_of_each_kind_unpack_in_order() {
    let mut raw = zlib_block(b"squeezed ");
    raw.extend(raw_block(b"stored "));
    raw.extend(zero_block(3));
    raw.extend(raw_block(b"end"));
    assert_eq!(unpack_blocks(&raw).unwrap(), b"squeezed stored \0\0\0end");
}

#[test]
fn an_unknown_block_kind_is_an_error() {
    let mut raw = 4u32.to_be_bytes().to_vec();
    raw.extend(0x0F70u16.to_be_bytes());
    raw.extend(4u16.to_be_bytes());
    raw.extend(b"abcd");
    let err = unpack_blocks(&raw).unwrap_err();
    assert!(err.to_string().contains("0x0f70"), "{err}");
}

#[test]
fn a_block_that_runs_past_the_end_is_an_error() {
    let mut raw = raw_block(b"stored");
    raw.truncate(raw.len() - 2);
    assert!(unpack_blocks(&raw).is_err());
}

// ── Hostile payloads ─────────────────────────────────────────────────────────

/// No block of the game unpacks to more than 64 KiB.
#[test]
fn a_zeros_block_bigger_than_any_block_is_an_error() {
    assert_eq!(
        unpack_blocks(&zero_block(0x1_0000)).unwrap().len(),
        0x1_0000
    );
    assert!(unpack_blocks(&zero_block(0x1_0001)).is_err());
    assert!(unpack_blocks(&zero_block(u32::MAX)).is_err());
}

#[test]
fn a_zlib_block_bigger_than_any_block_is_an_error() {
    // A megabyte of zeros packs to about a kilobyte.
    let raw = zlib_block(&vec![0; 1 << 20]);
    assert!(raw.len() < 2048, "{}", raw.len());
    assert!(unpack_blocks(&raw).is_err());
}

#[test]
fn blocks_that_unpack_past_the_payload_limit_are_an_error() {
    let raw = zero_block(0x1_0000).repeat(4);
    assert_eq!(unpack_blocks_up_to(&raw, 0x4_0000).unwrap().len(), 0x4_0000);
    assert!(unpack_blocks_up_to(&raw, 0x3_FFFF).is_err());
}

/// Give a payload another size in the install's catalogue.
fn set_cat_size(inst: &Install, sha: [u8; 20], size: u32) {
    let path = inst.root.join("Data").join("cas.cat");
    let mut cat = fs::read(&path).unwrap();
    let at = cat.windows(20).position(|w| w == sha).unwrap();
    cat[at + 24..at + 28].copy_from_slice(&size.to_le_bytes());
    fs::write(path, cat).unwrap();
}

#[test]
fn a_payload_shorter_than_a_block_header_is_an_error_not_a_panic() {
    let inst = install("tiny");
    set_cat_size(&inst, SHA_EBX, 4);
    let a = Archive::open(&inst.root).unwrap();
    assert!(a.read_payload_start(&SHA_EBX).is_err());
    assert!(a.read_payload(&SHA_EBX).is_err());
    // Finding assets by id passes over it.
    assert_eq!(a.ebx_name(&EBX_FILE), None);
}

#[test]
fn a_payload_said_to_run_past_its_archive_is_refused_before_it_is_read() {
    let inst = install("pastend");
    set_cat_size(&inst, SHA_EBX, u32::MAX);
    let a = Archive::open(&inst.root).unwrap();
    for err in [
        a.read_ebx("da3/props/staff").unwrap_err(),
        a.read_payload_start(&SHA_EBX).unwrap_err(),
    ] {
        assert!(matches!(err, FrostbiteError::Malformed(_)), "{err}");
        assert!(err.to_string().contains("cas_01.cas"), "{err}");
    }
}

#[test]
fn a_bundle_said_to_be_bigger_than_its_superbundle_is_an_error() {
    let inst = install("bigbundle");
    let toc = encode(&V::Obj(vec![
        ("cas", V::Bool(true)),
        (
            "bundles",
            V::List(vec![V::Obj(vec![
                ("id", V::Str("win32/levels/one")),
                ("offset", V::Long(0)),
                ("size", V::Long(1 << 40)),
            ])]),
        ),
    ]));
    let win = inst.root.join("Data").join("Win32").join("levels");
    fs::write(win.join("one.toc"), signed_toc(&toc, None)).unwrap();
    let err = Archive::open(&inst.root).unwrap_err();
    assert!(matches!(err, FrostbiteError::Malformed(_)), "{err}");
    assert!(err.to_string().contains("one.sb"), "{err}");
}

// ── A whole install ──────────────────────────────────────────────────────────

#[test]
fn an_install_opens_and_counts_what_it_holds() {
    let inst = install("counts");
    let a = Archive::open(&inst.root).unwrap();
    assert_eq!((a.ebx_count(), a.res_count(), a.chunk_count()), (1, 1, 2));
}

#[test]
fn ebx_is_found_by_name_whatever_the_case() {
    let inst = install("ebx");
    let a = Archive::open(&inst.root).unwrap();
    assert_eq!(a.read_ebx("da3/props/staff").unwrap(), ebx_material());
    assert_eq!(a.read_ebx("DA3/Props/STAFF").unwrap(), ebx_material());
    assert_eq!(a.ebx_names().collect::<Vec<_>>(), ["da3/props/staff"]);
}

#[test]
fn a_resource_comes_back_with_its_type_and_meta() {
    let inst = install("res");
    let a = Archive::open(&inst.root).unwrap();
    let entry = a.res("da3/props/staff_mesh", MESH_SET).unwrap();
    assert_eq!(entry.meta, vec![9; 16]);
    assert_eq!(entry.rid, -5);
    assert_eq!(entry.original_size, 8);
    assert_eq!(
        a.read_res("da3/props/staff_mesh", MESH_SET).unwrap(),
        b"mesh set"
    );
    let listed: Vec<_> = a.res_names().collect();
    assert_eq!(listed, [("da3/props/staff_mesh", MESH_SET)]);
}

#[test]
fn chunks_from_bundles_and_from_the_toc_both_read() {
    let inst = install("chunks");
    let a = Archive::open(&inst.root).unwrap();
    assert_eq!(a.read_chunk(&GUID_CHUNK).unwrap(), [0u8; 6]);
    assert_eq!(a.read_chunk(&GUID_LOOSE).unwrap(), b"loose chunk");
}

#[test]
fn a_name_that_is_not_there_is_named_in_the_error() {
    let inst = install("missing");
    let a = Archive::open(&inst.root).unwrap();
    let err = a.read_ebx("da3/props/nothing").unwrap_err();
    assert!(err.to_string().contains("da3/props/nothing"), "{err}");
    assert!(a.read_res("da3/props/staff_mesh", 1).is_err());
    assert!(a.read_chunk(&[0; 16]).is_err());
}

#[test]
fn a_folder_without_a_catalogue_is_not_an_install() {
    let root = std::env::temp_dir().join(format!("rd-fb-empty-{}", std::process::id()));
    fs::create_dir_all(&root).unwrap();
    let err = Archive::open(&root).unwrap_err();
    let _ = fs::remove_dir_all(&root);
    assert!(matches!(err, FrostbiteError::NotAnInstall(_)), "{err}");
}

#[test]
fn a_missing_data_archive_is_named_in_the_error() {
    let inst = install("nocas");
    let a = Archive::open(&inst.root).unwrap();
    fs::remove_file(inst.root.join("Data").join("cas_02.cas")).unwrap();
    let err = a.read_chunk(&GUID_LOOSE).unwrap_err();
    assert!(err.to_string().contains("cas_02.cas"), "{err}");
}

// ── A flat listing for browsing ──────────────────────────────────────────────

#[test]
fn files_list_assets_and_resources_under_browsable_paths() {
    let inst = install("files");
    let a = Archive::open(&inst.root).unwrap();
    let files = a.files();
    let paths: Vec<_> = files.iter().map(|f| f.path.as_str()).collect();
    assert_eq!(
        paths,
        ["da3/props/staff.ebx", "da3/props/staff_mesh.MeshSet"]
    );
    assert_eq!(a.read_payload(&files[0].sha1).unwrap(), ebx_material());
    assert_eq!(a.read_payload(&files[1].sha1).unwrap(), b"mesh set");
}

#[test]
fn resource_types_have_names_and_the_rest_show_their_number() {
    assert_eq!(res_extension(0x5C49_54A6), "Texture");
    assert_eq!(res_extension(0x49B1_56D4), "MeshSet");
    assert_eq!(res_extension(0x51A3_C853), "AssetBank");
    assert_eq!(res_extension(0x0000_ABCD), "res_0000abcd");
}

#[test]
fn a_browsable_path_leads_back_to_its_resource() {
    assert_eq!(
        split_res_path("da3/props/staff_mesh.MeshSet"),
        Some(("da3/props/staff_mesh", 0x49B1_56D4))
    );
    assert_eq!(
        split_res_path("a/b.res_0000abcd"),
        Some(("a/b", 0x0000_ABCD))
    );
    assert_eq!(split_res_path("da3/props/staff.ebx"), None);
    assert_eq!(split_res_path("no extension"), None);
}

// ── Finding assets by id ─────────────────────────────────────────────────────

/// Assets point at each other by file id, so an id leads back to a name.
#[test]
fn an_asset_is_found_by_its_file_id() {
    let inst = install("guids");
    let a = Archive::open(&inst.root).unwrap();
    assert_eq!(a.ebx_name(&EBX_FILE), Some("da3/props/staff"));
    assert_eq!(a.ebx_name(&[0; 16]), None);
}

#[test]
fn the_start_of_a_payload_reads_without_the_rest() {
    let inst = install("start");
    let a = Archive::open(&inst.root).unwrap();
    let files = a.files();
    // The mesh resource is a stored block then a zlib block; the start is
    // the first block alone.
    assert_eq!(a.read_payload_start(&files[1].sha1).unwrap(), b"mesh ");
    assert_eq!(
        a.read_payload_start(&files[0].sha1).unwrap(),
        ebx_material()
    );
}
