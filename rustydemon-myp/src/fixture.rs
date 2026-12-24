//! Made-up archives and a small made-up install, laid out the way the game
//! lays them out.
//!
//! For this crate's tests and, through the `fixture` feature, for the tests
//! of crates that open an install.

use std::{fs, path::PathBuf};

use crate::hash_path;

/// "peench peench " eight times over, as `zstd -19` wrote it.
pub const ZSTD: [u8; 28] = [
    0x28, 0xb5, 0x2f, 0xfd, 0x04, 0x68, 0x7d, 0x00, 0x00, 0x40, 0x70, 0x65, 0x65, 0x6e, 0x63, 0x68,
    0x20, 0x70, 0x01, 0x00, 0x45, 0x69, 0xe1, 0x02, 0x11, 0xe9, 0x3e, 0x10,
];
/// The same text through zlib, as older archives store it.
pub const ZLIB: [u8; 18] = [
    0x78, 0xda, 0x2b, 0x48, 0x4d, 0xcd, 0x4b, 0xce, 0x50, 0x28, 0xa0, 0x17, 0x05, 0x00, 0x26, 0xcf,
    0x29, 0x31,
];

pub fn text() -> Vec<u8> {
    b"peench peench ".repeat(8)
}

/// One file to put in a made-up archive.
pub struct Made {
    hash: u64,
    stored: Vec<u8>,
    size: u32,
    compression: u16,
}

pub fn made(hash: u64, stored: &[u8], size: usize, compression: u16) -> Made {
    Made {
        hash,
        stored: stored.to_vec(),
        size: size as u32,
        compression,
    }
}

pub fn header(table_offset: u64, count: u32) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(b"MYP\0");
    out.extend_from_slice(&6u32.to_le_bytes());
    out.extend_from_slice(&0xfd23_ec43u32.to_le_bytes());
    out.extend_from_slice(&table_offset.to_le_bytes());
    out.extend_from_slice(&1000u32.to_le_bytes());
    out.extend_from_slice(&count.to_le_bytes());
    out.resize(0x28, 0);
    out
}

pub fn entry(
    offset: u64,
    header_size: u32,
    stored: u32,
    size: u32,
    hash: u64,
    comp: u16,
) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(&offset.to_le_bytes());
    out.extend_from_slice(&header_size.to_le_bytes());
    out.extend_from_slice(&stored.to_le_bytes());
    out.extend_from_slice(&size.to_le_bytes());
    out.extend_from_slice(&hash.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&comp.to_le_bytes());
    assert_eq!(out.len(), 34);
    out
}

pub fn table(entries: &[Vec<u8>], next: u64) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(&(entries.len() as u32).to_le_bytes());
    out.extend_from_slice(&next.to_le_bytes());
    for e in entries {
        out.extend_from_slice(e);
    }
    out
}

/// An archive of the given files, each behind a four byte header of its
/// own, with `per_table` entries to a table.
pub fn archive(files: &[Made], per_table: usize) -> Vec<u8> {
    let mut out = header(0, files.len() as u32);
    let mut rows = Vec::new();
    for f in files {
        let offset = out.len() as u64;
        out.extend_from_slice(&[2, 0, 4, 0]);
        out.extend_from_slice(&f.stored);
        rows.push(entry(
            offset,
            4,
            f.stored.len() as u32,
            f.size,
            f.hash,
            f.compression,
        ));
    }
    let first = out.len() as u64;
    out[12..20].copy_from_slice(&first.to_le_bytes());
    let chunks: Vec<&[Vec<u8>]> = rows.chunks(per_table.max(1)).collect();
    for (i, chunk) in chunks.iter().enumerate() {
        let size = 12 + 34 * chunk.len();
        let next = if i + 1 < chunks.len() {
            (out.len() + size) as u64
        } else {
            0
        };
        out.extend_from_slice(&table(chunk, next));
    }
    out
}

pub fn three_files() -> Vec<u8> {
    archive(
        &[
            made(0x11, &ZSTD, text().len(), 1),
            made(0x22, &ZLIB, text().len(), 1),
            made(0x33, b"as it is", 8, 0),
        ],
        1000,
    )
}

/// A path the made-up install holds a file under: a model its manifest
/// names.
pub const NAMED_PATH: &str = "/resources/art/dynamic/hair/model/hair_bfn_crab_a01.gr2";
/// What that file holds.
pub const NAMED_BODY: &[u8] = b"GAWB crab hair";
/// Where the made-up install keeps its manifest.
pub const MANIFEST_PATH: &str = "/resources/art/dynamic/hair/index.xml";
/// The material the manifest names for the model.
pub const MATERIAL_PATH: &str = "/resources/art/shaders/materials/hair_crab_a01.mat";
/// The texture that material names.
pub const TEXTURE_PATH: &str = "/resources/art/dynamic/hair/texture/hair_crab_a01_d.dds";
/// What the texture file holds.
pub const TEXTURE_BODY: &[u8] = b"DDS crab hair";
/// The hash of a file the made-up install holds under no known path.
pub const UNNAMED_HASH: u64 = 0x0123_4567_89AB_CDEF;
/// What that file holds.
pub const UNNAMED_BODY: &[u8] = b"as it is";
/// The archives of the made-up install, without `.tor`, in order.
pub const ARCHIVES: [&str; 2] = ["swtor_main_art_dynamic_hair_1", "swtor_main_gfx_1"];
/// How many files the made-up install holds.
pub const FILES: usize = 6;

/// The made-up install's manifest: one model, for one body type, with one
/// material.
pub fn manifest() -> Vec<u8> {
    br#"<Assets>
  <Asset>
    <ID>7001</ID>
    <ArtName>hair_crab</ArtName>
    <BaseFile>/art/dynamic/hair/model/hair_[bt]_crab_a01.gr2</BaseFile>
    <Attachments />
    <Materials>
      <Material id="7002" name="crab" filename="/art/shaders/materials/hair_crab_a01.mat" />
    </Materials>
    <Bodytypes>
      <Bodytype>bfn</Bodytype>
    </Bodytypes>
  </Asset>
</Assets>"#
        .to_vec()
}

/// The made-up install's one material.
pub fn material() -> Vec<u8> {
    br#"<Material>
  <Derived>HairC</Derived>
  <input>
    <semantic>DiffuseMap</semantic>
    <type>texture</type>
    <value>art\dynamic\hair\texture\hair_crab_a01_d</value>
  </input>
</Material>"#
        .to_vec()
}

/// A made-up install, removed when dropped.
pub struct Install {
    pub root: PathBuf,
}

impl Drop for Install {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

/// An install of two archives.  The first holds a manifest and what it
/// leads to: a model, its material and the material's texture.  The second
/// holds two files nothing names, one packed and one stored as it is.
pub fn install(tag: &str) -> Install {
    let root = std::env::temp_dir().join(format!("rd-myp-{tag}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    let assets = root.join("Assets");
    fs::create_dir_all(&assets).unwrap();
    let whole = |path: &str, body: &[u8]| made(hash_path(path), body, body.len(), 0);
    let named = [
        whole(NAMED_PATH, NAMED_BODY),
        whole(MANIFEST_PATH, &manifest()),
        whole(MATERIAL_PATH, &material()),
        whole(TEXTURE_PATH, TEXTURE_BODY),
    ];
    let unnamed = archive(
        &[
            made(0x11, &ZSTD, text().len(), 1),
            made(UNNAMED_HASH, UNNAMED_BODY, UNNAMED_BODY.len(), 0),
        ],
        1000,
    );
    fs::write(
        assets.join(format!("{}.tor", ARCHIVES[0])),
        archive(&named, 1000),
    )
    .unwrap();
    fs::write(assets.join(format!("{}.tor", ARCHIVES[1])), unnamed).unwrap();
    Install { root }
}
