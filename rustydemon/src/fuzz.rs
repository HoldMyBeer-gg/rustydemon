//! One entry per file reader in the app, for the fuzz targets in `fuzz/`.
//!
//! Each takes the bytes of a file as an archive would hand them over and
//! throws the result away: the only thing under test is that the reader
//! comes back, with a value or an error, whatever the bytes are.

use crate::preview::{
    adt_lite, d3_ani, d3_app, d3_stl, d3_tex, db2, db_defs, db_table, dds, grp_format, m2, m2_anim,
    m2_lite, m3, pcx,
};

pub fn d3_ani(data: &[u8]) {
    let _ = d3_ani::parse(data);
}

pub fn d3_app(data: &[u8]) {
    let _ = d3_app::parse(data);
}

pub fn d3_stl(data: &[u8]) {
    let _ = d3_stl::parse(data);
}

pub fn d3_tex(data: &[u8]) {
    let _ = d3_tex::decode(data);
}

pub fn pow(data: &[u8]) {
    if let Some(p) = crate::pow_preview::PowPreview::parse(data) {
        let _ = p.summary();
    }
}

pub fn m2(data: &[u8]) {
    let _ = m2_lite::M2Lite::parse(data);
    let _ = m2_anim::sequences(data);
    let _ = m2_anim::anim_files(data);
    // The model's own bytes stand in for every outside animation file.
    let _ = m2_anim::clips(data, &|_, _| Some(m2_anim::anim_blob(data).to_vec()));
}

pub fn skin(data: &[u8]) {
    let _ = m2::read_skin(data);
}

pub fn m3(data: &[u8]) {
    let _ = m3::parse(data);
}

pub fn db2(data: &[u8]) {
    let _ = db2::Table::parse_text(data, &[0, 1, 2, 3], &[1]);
}

/// The first half as a table, the second as definitions of it.
pub fn db_defs(data: &[u8]) {
    let _ = db_defs::Definitions::parse(data);
    let (table, defs) = data.split_at(data.len() / 2);
    let defs = db_defs::Definitions::parse(defs).ok();
    if let Ok(grid) = db_table::Grid::read(table, defs.as_ref()) {
        grid.matching("1");
        let _ = grid.csv();
    }
}

pub fn grp(data: &[u8]) {
    let _ = grp_format::Grp::parse(data);
    let _ = grp_format::read_palette(data);
}

pub fn pcx(data: &[u8]) {
    let _ = pcx::decode_pcx_indices(data);
    let _ = pcx::parse_palette_file(data);
}

pub fn dds(data: &[u8]) {
    let _ = dds::decode(data);
}

pub fn adt(data: &[u8]) {
    let _ = adt_lite::parse(data);
}

pub fn tex(data: &[u8]) {
    let _ = crate::tex_preview::decode_tex(data, "fuzz.tex");
}

pub fn text(data: &[u8]) {
    let _ = crate::text_preview::decode(None, data);
}

pub fn vid(data: &[u8]) {
    let _ = crate::vid_preview::looks_like_child_stub(data);
}
