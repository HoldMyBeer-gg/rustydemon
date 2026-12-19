//! ADT terrain preview plugin.
//!
//! Parses a WoW ADT root file via `wow-adt`, walks all 256 `MCNK` chunks
//! and emits a single [`Mesh3dCpu`] that the existing 3D viewport can
//! render.  Texture splatting and adjacent-tile streaming are future
//! commits; this pass just draws the heightmap so the whole tile's
//! geometry is visible end to end.
//!
//! ## Mesh shape per MCNK
//!
//! Each MCNK is a 33.333-yard square of terrain stored as 145 vertices:
//!
//! - 81 **outer** vertices on a 9×9 grid (corners of 8×8 quads)
//! - 64 **inner** vertices on an 8×8 grid, offset by half a step: one
//!   per quad, at the quad's center
//!
//! Triangulation per quad is a 4-triangle fan around the inner vertex:
//!
//! ```text
//!  outer(x,y) --------- outer(x+1,y)
//!       |\            /|
//!       | \          / |
//!       |  inner(x,y)  |
//!       | /          \ |
//!       |/            \|
//!  outer(x,y+1) ------ outer(x+1,y+1)
//! ```
//!
//! 64 quads × 4 triangles = 256 triangles per MCNK, 65,536 per ADT tile.

// Not yet moved to checked indexing and arithmetic.
#![allow(clippy::indexing_slicing, clippy::arithmetic_side_effects)]

use std::sync::Arc;

use super::{Mesh3dCpu, MeshBatch, PreviewOutput, PreviewPlugin};

pub struct AdtPreview;

/// 1/16 of a WoW ADT tile, in game yards.  Matches `CHUNKSIZE` in every
/// WoW client since vanilla.  An ADT tile is 16×16 MCNKs = 533.333 yards.
const MCNK_SIZE: f32 = 33.333_332;
/// Distance between adjacent outer-grid vertices inside a single MCNK.
const OUTER_STEP: f32 = MCNK_SIZE / 8.0;
/// Vertices on one axis of the outer grid.
const OUTER_DIM: usize = 9;
/// Vertices on one axis of the inner grid.
const INNER_DIM: usize = 8;
/// Total vertices contributed by one MCNK to the mesh.
const VERTS_PER_MCNK: usize = OUTER_DIM * OUTER_DIM + INNER_DIM * INNER_DIM; // 145

impl PreviewPlugin for AdtPreview {
    fn name(&self) -> &str {
        ".adt (WoW terrain)"
    }

    fn can_preview(&self, filename: &str, _data: &[u8]) -> bool {
        let lower = filename.to_ascii_lowercase();
        // Accept the root `.adt` only.  Retail WoW splits terrain across
        // `foo.adt` (heights, the thing we want), `foo_tex0.adt`
        // (texture layers), `foo_obj0.adt` (doodad placements) etc.
        // The split ones end in `_tex0.adt` / `_obj0.adt` / `_lod.adt`
        // and we skip them. They don't carry MCNK height data.
        lower.ends_with(".adt")
            && !lower.ends_with("_tex0.adt")
            && !lower.ends_with("_tex1.adt")
            && !lower.ends_with("_obj0.adt")
            && !lower.ends_with("_obj1.adt")
            && !lower.ends_with("_lod.adt")
    }

    fn build(
        &self,
        filename: &str,
        data: &[u8],
        _ctx: &egui::Context,
        _fetch: &super::SiblingFetcher<'_>,
    ) -> PreviewOutput {
        let mut out = PreviewOutput::new();

        let chunks = match super::adt_lite::parse(data) {
            Ok(c) => c,
            Err(e) => {
                out.text = Some(format!("ADT parse failed: {e}"));
                return out;
            }
        };
        let chunk_count = chunks.len();
        if chunk_count == 0 {
            out.text = Some(".adt has no MCNK terrain chunks. It may be a stub file.".into());
            return out;
        }

        // ── Build the mesh ────────────────────────────────────────────
        // Room only for chunks with heights: each of those takes real bytes
        // in the file, where an empty chunk header takes eight.
        let solid = chunks.iter().filter(|c| c.heights.is_some()).count();
        let mut positions: Vec<[f32; 3]> = Vec::with_capacity(solid * VERTS_PER_MCNK);
        let mut uvs: Vec<[f32; 2]> = Vec::with_capacity(solid * VERTS_PER_MCNK);
        let mut indices: Vec<u32> = Vec::with_capacity(solid * 256 * 3); // 256 tris per chunk

        let mut bbox_min = [f32::INFINITY; 3];
        let mut bbox_max = [f32::NEG_INFINITY; 3];

        for mcnk in chunks.iter() {
            if mcnk.heights.is_none() {
                continue;
            }

            // The header position is stored as `[Z, X, Y]`: Z is vertical.
            let raw_pos = mcnk.position;
            let base_x = raw_pos[1];
            let base_y = raw_pos[2];
            let base_z = raw_pos[0];

            let vert_offset = positions.len() as u32;

            // Outer 9×9 grid (vertex indices 0..81 within this chunk).
            for iy in 0..OUTER_DIM {
                for ix in 0..OUTER_DIM {
                    let rel_h = mcnk.outer(ix, iy);
                    let x = base_x + ix as f32 * OUTER_STEP;
                    let y = base_y + iy as f32 * OUTER_STEP;
                    let z = base_z + rel_h;
                    positions.push([x, y, z]);
                    uvs.push([0.0, 0.0]);
                    bbox_grow(&mut bbox_min, &mut bbox_max, [x, y, z]);
                }
            }

            // Inner 8×8 grid (vertex indices 81..145 within this chunk),
            // offset by half a step so each inner vertex sits at the
            // centre of an outer quad.
            for iy in 0..INNER_DIM {
                for ix in 0..INNER_DIM {
                    let rel_h = mcnk.inner(ix, iy);
                    let x = base_x + (ix as f32 + 0.5) * OUTER_STEP;
                    let y = base_y + (iy as f32 + 0.5) * OUTER_STEP;
                    let z = base_z + rel_h;
                    positions.push([x, y, z]);
                    uvs.push([0.0, 0.0]);
                    bbox_grow(&mut bbox_min, &mut bbox_max, [x, y, z]);
                }
            }

            // Helper closures to turn (ix, iy) grid coordinates into the
            // global vertex index we just pushed.
            let outer =
                |ix: usize, iy: usize| -> u32 { vert_offset + (iy * OUTER_DIM + ix) as u32 };
            let inner = |ix: usize, iy: usize| -> u32 {
                vert_offset + (OUTER_DIM * OUTER_DIM + iy * INNER_DIM + ix) as u32
            };

            // 4-triangle fan per quad around the inner vertex.  Winding
            // order is consistent so back-face culling picks the right
            // side when the renderer adds it later.
            for qy in 0..INNER_DIM {
                for qx in 0..INNER_DIM {
                    let tl = outer(qx, qy);
                    let tr = outer(qx + 1, qy);
                    let br = outer(qx + 1, qy + 1);
                    let bl = outer(qx, qy + 1);
                    let c = inner(qx, qy);

                    indices.extend_from_slice(&[tl, tr, c]);
                    indices.extend_from_slice(&[tr, br, c]);
                    indices.extend_from_slice(&[br, bl, c]);
                    indices.extend_from_slice(&[bl, tl, c]);
                }
            }
        }

        if positions.is_empty() {
            out.text =
                Some(".adt terrain has no MCVT height data, so no mesh can be built.".into());
            return out;
        }

        let index_count = indices.len() as u32;
        let batches = vec![MeshBatch {
            start_index: 0,
            index_count,
            material_id: u32::MAX, // fallback colour
            blend: Default::default(),
        }];

        let mesh = Mesh3dCpu {
            positions,
            uvs,
            indices,
            bbox_min,
            bbox_max,
            batches,
            materials: Vec::new(),
        };

        let stem = std::path::Path::new(filename)
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or(filename);
        out.text = Some(format!(
            "ADT terrain: {stem}\n\
             {chunk_count} MCNK chunks\n\
             {} vertices, {} triangles\n\
             bbox: ({:.0}, {:.0}, {:.0}) → ({:.0}, {:.0}, {:.0})",
            mesh.positions.len(),
            mesh.indices.len() / 3,
            bbox_min[0],
            bbox_min[1],
            bbox_min[2],
            bbox_max[0],
            bbox_max[1],
            bbox_max[2],
        ));
        out.mesh3d = Some(Arc::new(mesh));
        out
    }
}

fn bbox_grow(min: &mut [f32; 3], max: &mut [f32; 3], p: [f32; 3]) {
    for i in 0..3 {
        if p[i] < min[i] {
            min[i] = p[i];
        }
        if p[i] > max[i] {
            max[i] = p[i];
        }
    }
}
