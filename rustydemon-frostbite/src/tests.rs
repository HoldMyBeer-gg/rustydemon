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
