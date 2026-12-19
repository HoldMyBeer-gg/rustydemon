//! `inspect` subcommand: print format-specific metadata for a local file.
//!
//! Reads a file from disk and runs the appropriate parser based on magic
//! bytes / extension.  Prints a text summary to stdout: the same kind
//! of info the GUI preview panel shows, minus GPU rendering.
//!
//! Supported formats:
//! - `.model` / Granny3D (`rustydemon-gr2`)
//! - `.m2` / WoW M2 (`wow-alchemy-m2`)
//! - `.wmo` / WoW WMO (`wow-wmo`)
//! - `.blp` / BLP texture (`rustydemon-blp2`)
//! - `.texture` / D2R `<DE(` container

// Not yet moved to checked indexing and arithmetic.
#![allow(clippy::indexing_slicing, clippy::arithmetic_side_effects)]

#[path = "../../rustydemon/src/preview/m2_lite.rs"]
mod m2_lite;
use m2_lite::M2Lite;

use std::io::Cursor;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use clap::Args;

#[derive(Debug, Args)]
pub struct InspectArgs {
    /// Path to a local file, OR a virtual path inside a CASC archive
    /// (when --archive is set).
    pub file: String,

    /// CASC game installation root.  When set, `file` is treated as a
    /// virtual path inside the archive (e.g.
    /// `Creature/LadySylvanasWindrunner/LadySylvanasWindrunner.m2`).
    #[arg(long, short = 'a')]
    pub archive: Option<PathBuf>,

    /// Community listfile (required for WoW path resolution when using
    /// --archive).
    #[arg(long, short = 'l')]
    pub listfile: Option<PathBuf>,

    /// Extract by FileDataID instead of path (use with --archive).
    #[arg(long)]
    pub fdid: Option<u32>,

    /// Product UID (auto-detected if omitted).
    #[arg(long)]
    pub product: Option<String>,

    /// Export mesh geometry as Wavefront OBJ to this path.
    #[arg(long)]
    pub obj: Option<PathBuf>,

    /// Render the mesh to a PNG file (headless wgpu, no window).
    #[arg(long)]
    pub png: Option<PathBuf>,

    /// Path to a TACT key file (wowdev space-separated format: KEY_NAME KEY_VALUE).
    /// Loads additional decryption keys for encrypted BLTE blocks at runtime.
    #[arg(long)]
    pub tact_keys: Option<PathBuf>,
}

pub fn run(args: &InspectArgs) -> Result<()> {
    if let Some(key_path) = &args.tact_keys {
        let n = rustydemon_lib::key_service::load_keys_from_file(key_path)
            .with_context(|| format!("loading TACT keys from {}", key_path.display()))?;
        eprintln!("  tact-keys: loaded {n} key(s) from {}", key_path.display());
    }

    let (data, filename, casc) = if let Some(archive_path) = &args.archive {
        let (data, filename, casc) = load_from_archive(
            archive_path,
            &args.file,
            args.fdid,
            args.listfile.as_deref(),
            args.product.as_deref(),
        )?;
        (data, filename, Some(casc))
    } else {
        let path = Path::new(&args.file);
        let data = std::fs::read(path).with_context(|| format!("reading {}", path.display()))?;
        let filename = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        (data, filename, None)
    };

    if data.is_empty() {
        println!("(empty file)");
        return Ok(());
    }

    // Dispatch on magic bytes, then fall back to extension.
    if rustydemon_gr2::has_granny_magic(&data) {
        inspect_granny(&data, args.obj.as_deref(), args.png.as_deref())?;
    } else if data.len() >= 4 && (&data[..4] == b"MD20" || &data[..4] == b"MD21") {
        inspect_m2(
            &data,
            &filename,
            casc.as_ref(),
            args.obj.as_deref(),
            args.png.as_deref(),
        )?;
    } else if data.len() >= 4 && &data[..4] == b"REVM" {
        inspect_wmo(&data, &filename, args.obj.as_deref())?;
    } else if data.len() >= 4 && &data[..4] == b"BLP2" {
        inspect_blp(&data)?;
    } else if data.len() >= 4 && &data[..4] == b"<DE(" {
        inspect_texture_de(&data)?;
    } else {
        println!(
            "Unknown format (magic: {:02X?}, {} bytes)",
            &data[..data.len().min(8)],
            data.len()
        );
    }

    Ok(())
}

fn inspect_granny(data: &[u8], obj_path: Option<&Path>, png_path: Option<&Path>) -> Result<()> {
    use rustydemon_gr2::{ElementValue, GrannyFile};

    let gf =
        GrannyFile::from_bytes(data).map_err(|e| anyhow::anyhow!("Granny3D parse failed: {e}"))?;
    let summary = gf.summary();

    println!("D2R .model  (Granny3D)\n");
    println!(
        "Format            {} ({}-bit {:?})",
        gf.header.format,
        if gf.header.bits_64 { 64 } else { 32 },
        gf.header.endian
    );
    println!("File size         {} bytes", gf.file_info.total_size);
    println!("CRC-32            0x{:08X}", gf.file_info.crc32);
    println!("Sections          {}\n", summary.section_count);

    println!("Contents");
    println!("  Models          {}", summary.models);
    println!("  Meshes          {}", summary.meshes);
    println!("  Skeletons       {}", summary.skeletons);
    println!("  Animations      {}", summary.animations);
    println!("  Textures        {}\n", summary.textures);

    // Source file.
    for e in &gf.root_elements {
        if e.name == "FromFileName" {
            if let ElementValue::String(s) = &e.value {
                println!("Source file       {s}");
            }
        }
    }

    // Art tool info.
    if let Some(art_tool) = gf.find("ArtToolInfo") {
        if let ElementValue::Reference(children) = &art_tool.value {
            for e in children {
                match (e.name.as_str(), &e.value) {
                    ("FromArtToolName", ElementValue::String(s)) => {
                        println!("Authored in       {s}");
                    }
                    ("UnitsPerMeter", ElementValue::F32(v)) => {
                        println!("Units             {v:.4} per metre");
                    }
                    _ => {}
                }
            }
        }
    }

    // Texture filenames.
    let tex_names = gf.texture_filenames();
    if !tex_names.is_empty() {
        println!("\nTextures ({}):", tex_names.len());
        for name in &tex_names {
            println!("  {name}");
        }
    }

    // Mesh geometry.
    let meshes = gf.meshes();
    if !meshes.is_empty() {
        println!("\nMeshes ({}):", meshes.len());
        for m in &meshes {
            println!(
                "  '{}'  {} verts / {} tris  material={}  bbox=({:.2},{:.2},{:.2})..({:.2},{:.2},{:.2})",
                m.name,
                m.positions.len(),
                m.indices.len() / 3,
                m.material_index
                    .map(|i| i.to_string())
                    .unwrap_or_else(|| "none".into()),
                m.bbox_min[0], m.bbox_min[1], m.bbox_min[2],
                m.bbox_max[0], m.bbox_max[1], m.bbox_max[2],
            );
        }
    }

    // Top-level tree.
    println!("\nTop-level tree:");
    for e in &gf.root_elements {
        println!("  - {} :: {}", e.name, element_kind(&e.value));
    }

    // OBJ export.
    if let Some(path) = obj_path {
        if meshes.is_empty() {
            println!("\nNo geometry to export.");
        } else {
            write_obj_multi(path, &meshes)?;
        }
    }

    // PNG render.
    if let Some(path) = png_path {
        if meshes.is_empty() {
            println!("\nNo geometry to render.");
        } else {
            // Flatten all meshes into one RenderMesh.
            let mut positions: Vec<[f32; 3]> = Vec::new();
            let mut all_uvs: Vec<[f32; 2]> = Vec::new();
            let mut indices: Vec<u32> = Vec::new();
            let mut bbox_min = [f32::INFINITY; 3];
            let mut bbox_max = [f32::NEG_INFINITY; 3];
            for m in &meshes {
                let vbase = positions.len() as u32;
                positions.extend_from_slice(&m.positions);
                all_uvs.extend_from_slice(&m.uvs);
                indices.extend(m.indices.iter().map(|i| vbase + i));
                for axis in 0..3 {
                    bbox_min[axis] = bbox_min[axis].min(m.bbox_min[axis]);
                    bbox_max[axis] = bbox_max[axis].max(m.bbox_max[axis]);
                }
            }
            let render_mesh = crate::render::RenderMesh {
                positions,
                uvs: all_uvs,
                indices,
                bbox_min,
                bbox_max,
            };
            crate::render::render_to_png(&render_mesh, path, 800, 600)?;
        }
    }

    Ok(())
}

fn inspect_m2(
    data: &[u8],
    filename: &str,
    casc: Option<&rustydemon_lib::CascHandler>,
    obj_path: Option<&Path>,
    _png_path: Option<&Path>,
) -> Result<()> {
    let m2 = M2Lite::parse(data).map_err(|e| anyhow::anyhow!("M2 parse failed: {e}"))?;
    let is_chunked = m2.chunked;
    let skin_fdids = &m2.skin_fdids;
    let texture_fdids = &m2.texture_fdids;

    println!("M2 model  •  {filename}\n");
    println!(
        "Format        {}",
        if is_chunked {
            "MD21 (Legion+)"
        } else {
            "MD20 (legacy)"
        }
    );
    println!("Name          {}", m2.name);
    println!("Vertices      {}", m2.positions.len());
    println!("Textures      {}", m2.texture_count);
    println!("Materials     {}", m2.material_count);
    println!("Bones         {}", m2.bone_count);
    println!("Animations    {}", m2.animation_count);
    println!("Skin files    {}", skin_fdids.len());

    if !skin_fdids.is_empty() {
        println!("\nSkin FDIDs:");
        for (i, fdid) in skin_fdids.iter().enumerate() {
            println!("  [{i}] {fdid}");
        }
    }

    if !texture_fdids.is_empty() {
        println!("\nTexture FDIDs:");
        for (i, fdid) in texture_fdids.iter().enumerate() {
            println!("  [{i}] {fdid}");
        }
    }

    // Bounding box from header.
    let [lo, hi] = m2.bounding_box;
    println!(
        "\nBounding box  ({:.2}, {:.2}, {:.2}) .. ({:.2}, {:.2}, {:.2})",
        lo[0], lo[1], lo[2], hi[0], hi[1], hi[2],
    );

    // Chunks summary.
    if !m2.chunks.is_empty() {
        println!("\nChunks ({}):", m2.chunks.len());
        for (tag, size) in &m2.chunks {
            println!("  {}", chunk_label(tag, *size));
        }
    }

    // Texture lookup table.
    println!("\nTexture lookup table ({}):", m2.texture_lookup.len());
    for (i, &idx) in m2.texture_lookup.iter().enumerate() {
        let fdid_info = if idx >= 0 && (idx as usize) < texture_fdids.len() {
            format!(" → FDID {}", texture_fdids[idx as usize])
        } else {
            String::new()
        };
        println!("  [{i}] = {idx}{fdid_info}");
    }

    // ── Fetch SKIN file if we have a CASC handler ────────────────────────
    if let (Some(casc), Some(&skin_fdid)) = (casc, skin_fdids.first()) {
        use wow_alchemy_data::types::VWowStructR;
        use wow_alchemy_m2::skin::SkinVersion;
        use wow_alchemy_m2::Skin;

        match casc.open_file_by_fdid(skin_fdid) {
            Ok(skin_bytes) => {
                let mut skin_reader = Cursor::new(skin_bytes.as_slice());
                let checked = rustydemon_lib::bounds::skin_lists_fit(&skin_bytes);
                match checked.and_then(|()| {
                    Skin::wow_read(&mut skin_reader, SkinVersion::V3).map_err(|e| e.to_string())
                }) {
                    Ok(skin) => {
                        println!(
                            "\nSKIN 0 (FDID {skin_fdid}): {} submeshes, {} texture_units, {} indices, {} triangles",
                            skin.submeshes.len(),
                            skin.texture_units.len(),
                            skin.indices.len(),
                            skin.triangles.len(),
                        );

                        println!("\nSubmeshes:");
                        for (i, s) in skin.submeshes.iter().enumerate() {
                            println!(
                                "  [{i}] id={} verts={}..+{} tris={}..+{}",
                                s.id,
                                s.vertex_start,
                                s.vertex_count,
                                s.triangle_start,
                                s.triangle_count,
                            );
                        }

                        println!("\nTexture units (render batches):");
                        for (i, tu) in skin.texture_units.iter().enumerate() {
                            let combo_idx = tu.texture_combo_index as usize;
                            let tex_idx = m2.texture_lookup.get(combo_idx).copied().unwrap_or(-1);
                            let fdid_info =
                                if tex_idx >= 0 && (tex_idx as usize) < texture_fdids.len() {
                                    format!(" → FDID {}", texture_fdids[tex_idx as usize])
                                } else {
                                    String::new()
                                };
                            println!(
                                "  [{i}] section={} layer={} shader=0x{:04X} mat_idx={} tex_combo={} tex_count={} → lookup[{}]={}{fdid_info}",
                                tu.skin_section_index,
                                tu.material_layer,
                                tu.shader_id,
                                tu.material_index,
                                tu.texture_combo_index,
                                tu.texture_count,
                                combo_idx,
                                tex_idx,
                            );
                        }
                    }
                    Err(e) => println!("\nSKIN parse failed: {e}"),
                }
            }
            Err(e) => println!("\nCould not fetch SKIN FDID {skin_fdid}: {e}"),
        }
    }

    // OBJ export.
    if let Some(path) = obj_path {
        let (positions, normals, uvs) = (&m2.positions, &m2.normals, &m2.uvs);

        println!(
            "\nOBJ export: writing {} vertices (no triangles: skin file not available from disk)",
            positions.len()
        );
        write_obj_verts_only(path, positions, normals, uvs)?;
    }

    Ok(())
}

fn inspect_wmo(data: &[u8], filename: &str, _obj_path: Option<&Path>) -> Result<()> {
    use wow_wmo::{parse_wmo, ParsedWmo};

    let mut reader = Cursor::new(data);
    match parse_wmo(&mut reader) {
        Ok(ParsedWmo::Root(root)) => {
            let mn = root.bounding_box_min;
            let mx = root.bounding_box_max;
            println!("WMO root  •  {filename}\n");
            println!("Version       {}", root.version);
            println!("Groups        {}", root.n_groups);
            println!("Materials     {}", root.n_materials);
            println!("Textures      {}", root.textures.len());
            println!("Portals       {}", root.n_portals);
            println!("Lights        {}", root.n_lights);
            println!("Doodad sets   {}", root.n_doodad_sets);
            println!(
                "\nBounding box  ({:.1}, {:.1}, {:.1}) .. ({:.1}, {:.1}, {:.1})",
                mn[0], mn[1], mn[2], mx[0], mx[1], mx[2],
            );
            if !root.textures.is_empty() {
                println!("\nTextures:");
                for (i, t) in root.textures.iter().enumerate() {
                    println!("  [{i}] {t}");
                }
            }
            if !root.group_file_ids.is_empty() {
                println!("\nGroup FDIDs:");
                for (i, fdid) in root.group_file_ids.iter().enumerate() {
                    println!("  [{i}] {fdid}");
                }
            }
        }
        Ok(ParsedWmo::Group(group)) => {
            let total_batches = group.trans_batch_count as u32
                + group.int_batch_count as u32
                + group.ext_batch_count as u32;
            println!("WMO group  •  {filename}\n");
            println!("Version       {}", group.version);
            println!("Vertices      {}", group.n_vertices);
            println!("Triangles     {}", group.n_triangles);
            println!(
                "Batches       {} (trans {} / int {} / ext {})",
                total_batches,
                group.trans_batch_count,
                group.int_batch_count,
                group.ext_batch_count,
            );
        }
        Err(e) => {
            println!("WMO magic detected but parse failed: {e}");
        }
    }

    Ok(())
}

fn inspect_blp(data: &[u8]) -> Result<()> {
    use rustydemon_blp2::BlpFile;

    let blp =
        BlpFile::from_bytes(data.to_vec()).map_err(|e| anyhow::anyhow!("BLP parse failed: {e}"))?;

    println!("BLP texture\n");
    println!("Dimensions    {}x{}", blp.width, blp.height);
    println!("Encoding      {:?}", blp.color_encoding);
    println!("Alpha size    {}", blp.alpha_size);
    println!("Mipmap count  {}", blp.mipmap_count());
    println!("File size     {} bytes", data.len());

    // Try decoding mip 0 to verify it works.
    match blp.get_pixels(0) {
        Ok((_, w, h)) => println!("\nMip 0 decode  OK ({w}x{h})"),
        Err(e) => println!("\nMip 0 decode  FAILED: {e}"),
    }

    Ok(())
}

fn inspect_texture_de(data: &[u8]) -> Result<()> {
    // Inline the small <DE( header parse: avoids pulling in the GUI crate.
    if data.len() < 0x2C {
        println!("<DE( header too short ({} bytes)", data.len());
        return Ok(());
    }

    let format_code = data[4];
    let width = u32::from_le_bytes(data[0x08..0x0C].try_into().unwrap());
    let height = u32::from_le_bytes(data[0x0C..0x10].try_into().unwrap());
    let mip_count = u32::from_le_bytes(data[0x1C..0x20].try_into().unwrap());

    println!("D2R .texture  (<DE( container)\n");
    println!("Dimensions    {width}x{height}");
    println!("Format code   0x{format_code:02X}");
    println!("Mip count     {mip_count}");
    println!("File size     {} bytes", data.len());

    // Block size class.
    if width > 0 && height > 0 && mip_count > 0 {
        let table_start = 0x24usize;
        if data.len() >= table_start + 8 {
            let mip0_size =
                u32::from_le_bytes(data[table_start..table_start + 4].try_into().unwrap()) as usize;
            let blocks = ((width.max(4) / 4) as usize) * ((height.max(4) / 4) as usize);
            let bpb = mip0_size.checked_div(blocks.max(1)).unwrap_or(0);
            let bc_guess = match bpb {
                8 => "BC1 or BC4 (8 bytes/block)",
                16 => "BC3, BC5, or BC7 (16 bytes/block)",
                _ => "unknown block size",
            };
            println!("Mip 0 size    {} bytes", mip0_size);
            println!("Block class   {bc_guess}");

            // Try decoding mip 0.
            let offset_field_pos = table_start + 4;
            if data.len() >= offset_field_pos + 4 {
                let self_rel = u32::from_le_bytes(
                    data[offset_field_pos..offset_field_pos + 4]
                        .try_into()
                        .unwrap(),
                ) as usize;
                let mip0_end = offset_field_pos
                    .checked_add(self_rel)
                    .and_then(|start| start.checked_add(mip0_size))
                    .filter(|&end| end <= data.len());
                if !mip_fits(width, height, mip0_size) {
                    println!("\nMip 0 decode  SKIPPED (too few bytes for {width}x{height})");
                } else if let Some(mip0_end) = mip0_end {
                    let mip = &data[mip0_end - mip0_size..mip0_end];
                    let w = width as usize;
                    let h = height as usize;
                    let mut pixels = vec![0u32; w * h];

                    // Try the likely BC format based on block size.
                    let (ok, name) = if bpb == 8 {
                        if texture2ddecoder::decode_bc1(mip, w, h, &mut pixels).is_ok() {
                            (true, "BC1")
                        } else if texture2ddecoder::decode_bc4(mip, w, h, &mut pixels).is_ok() {
                            (true, "BC4")
                        } else {
                            (false, "?")
                        }
                    } else if bpb == 16 {
                        if texture2ddecoder::decode_bc3(mip, w, h, &mut pixels).is_ok() {
                            (true, "BC3")
                        } else if texture2ddecoder::decode_bc7(mip, w, h, &mut pixels).is_ok() {
                            (true, "BC7")
                        } else if texture2ddecoder::decode_bc5(mip, w, h, &mut pixels).is_ok() {
                            (true, "BC5")
                        } else {
                            (false, "?")
                        }
                    } else {
                        (false, "?")
                    };

                    if ok {
                        println!("\nMip 0 decode  OK ({name})");
                    } else {
                        println!("\nMip 0 decode  FAILED (no BC codec matched)");
                    }
                }
            }
        }
    }

    Ok(())
}

fn element_kind(v: &rustydemon_gr2::ElementValue) -> String {
    use rustydemon_gr2::ElementValue;
    match v {
        ElementValue::Reference(c) => format!("Reference ({} children)", c.len()),
        ElementValue::ReferenceArray(g) => format!("ReferenceArray ({} entries)", g.len()),
        ElementValue::ArrayOfReferences(g) => {
            format!("ArrayOfReferences ({} entries)", g.len())
        }
        ElementValue::String(s) => format!("String {s:?}"),
        ElementValue::Transform(_) => "Transform".into(),
        ElementValue::F32(v) => format!("f32 {v}"),
        ElementValue::I32(v) => format!("i32 {v}"),
        ElementValue::Opaque(id) => format!("Opaque(type={id})"),
        ElementValue::Array(v) => format!("Array ({} entries)", v.len()),
    }
}

// ── OBJ export helpers ──────────────────────────────────────────────────────

/// Mesh data suitable for OBJ export.
struct ObjMesh<'a> {
    name: &'a str,
    positions: &'a [[f32; 3]],
    normals: &'a [[f32; 3]],
    uvs: &'a [[f32; 2]],
    indices: &'a [u32],
}

/// Write multiple Granny meshes to a single OBJ file with named groups.
fn write_obj_multi(path: &Path, meshes: &[rustydemon_gr2::Mesh]) -> Result<()> {
    let obj_meshes: Vec<ObjMesh<'_>> = meshes
        .iter()
        .map(|m| ObjMesh {
            name: &m.name,
            positions: &m.positions,
            normals: &m.normals,
            uvs: &m.uvs,
            indices: &m.indices,
        })
        .collect();
    write_obj_file(path, &obj_meshes)
}

/// Write an OBJ with vertices only (no faces). Used for M2 when the
/// skin file isn't available on disk.
fn write_obj_verts_only(
    path: &Path,
    positions: &[[f32; 3]],
    normals: &[[f32; 3]],
    uvs: &[[f32; 2]],
) -> Result<()> {
    use std::io::Write;
    let mut f = std::io::BufWriter::new(
        std::fs::File::create(path).with_context(|| format!("creating {}", path.display()))?,
    );
    writeln!(f, "# rustydemon-cli inspect --obj")?;
    writeln!(f, "# vertices only (no skin file for triangles)\n")?;
    for p in positions {
        writeln!(f, "v {:.6} {:.6} {:.6}", p[0], p[1], p[2])?;
    }
    for n in normals {
        writeln!(f, "vn {:.6} {:.6} {:.6}", n[0], n[1], n[2])?;
    }
    for uv in uvs {
        writeln!(f, "vt {:.6} {:.6}", uv[0], uv[1])?;
    }
    println!("Wrote {} to {}", positions.len(), path.display());
    Ok(())
}

/// Write one or more meshes to a Wavefront OBJ file.
fn write_obj_file(path: &Path, meshes: &[ObjMesh<'_>]) -> Result<()> {
    use std::io::Write;
    let mut f = std::io::BufWriter::new(
        std::fs::File::create(path).with_context(|| format!("creating {}", path.display()))?,
    );
    writeln!(f, "# rustydemon-cli inspect --obj")?;

    // OBJ uses 1-based global vertex indices across all groups, so we
    // track the running offset as we emit each mesh.
    let mut v_offset: u32 = 0;
    let mut total_verts: u32 = 0;
    let mut total_tris: u32 = 0;

    for mesh in meshes {
        writeln!(f, "\ng {}", mesh.name)?;

        for p in mesh.positions {
            writeln!(f, "v {:.6} {:.6} {:.6}", p[0], p[1], p[2])?;
        }
        for n in mesh.normals {
            writeln!(f, "vn {:.6} {:.6} {:.6}", n[0], n[1], n[2])?;
        }
        for uv in mesh.uvs {
            writeln!(f, "vt {:.6} {:.6}", uv[0], uv[1])?;
        }

        let has_normals = !mesh.normals.is_empty();
        let has_uvs = !mesh.uvs.is_empty();
        for tri in mesh.indices.as_chunks::<3>().0 {
            let (a, b, c) = (
                tri[0] + v_offset + 1,
                tri[1] + v_offset + 1,
                tri[2] + v_offset + 1,
            );
            match (has_uvs, has_normals) {
                (true, true) => writeln!(f, "f {a}/{a}/{a} {b}/{b}/{b} {c}/{c}/{c}")?,
                (true, false) => writeln!(f, "f {a}/{a} {b}/{b} {c}/{c}")?,
                (false, true) => writeln!(f, "f {a}//{a} {b}//{b} {c}//{c}")?,
                (false, false) => writeln!(f, "f {a} {b} {c}")?,
            }
        }

        total_verts += mesh.positions.len() as u32;
        total_tris += mesh.indices.len() as u32 / 3;
        v_offset += mesh.positions.len() as u32;
    }

    println!(
        "Wrote {total_verts} verts / {total_tris} tris to {}",
        path.display()
    );
    Ok(())
}

/// Load a file from a CASC archive by virtual path.
fn load_from_archive(
    archive_path: &Path,
    virtual_path: &str,
    fdid: Option<u32>,
    listfile: Option<&Path>,
    product: Option<&str>,
) -> Result<(Vec<u8>, String, rustydemon_lib::CascHandler)> {
    use rustydemon_lib::{CascConfig, CascHandler};

    let product = product.map(String::from).unwrap_or_else(|| {
        CascConfig::detect_products(archive_path)
            .into_iter()
            .next()
            .unwrap_or_else(|| "wow".into())
    });

    eprintln!("Opening {} (product: {product})", archive_path.display());
    let mut casc = CascHandler::open_local(archive_path, &product)
        .with_context(|| format!("opening {}", archive_path.display()))?;
    casc.load_builtin_paths();

    if let Some(lf) = listfile {
        let content = std::fs::read_to_string(lf)
            .with_context(|| format!("reading listfile {}", lf.display()))?;
        let fdid_map = casc.fdid_hash_snapshot();
        let (filenames, tree) = rustydemon_lib::prepare_listfile(&content, &fdid_map);
        eprintln!("  listfile: {} entries", filenames.len());
        casc.apply_listfile(filenames, tree);
    }

    let (data, label) = if let Some(id) = fdid {
        let data = casc
            .open_file_by_fdid(id)
            .with_context(|| format!("opening FDID {id} from archive"))?;
        (data, format!("FDID {id}"))
    } else {
        let data = casc
            .open_file_by_name(virtual_path)
            .with_context(|| format!("opening {virtual_path} from archive"))?;
        (data, virtual_path.to_string())
    };

    let filename = Path::new(virtual_path)
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| virtual_path.to_string());

    eprintln!("  loaded {} ({} bytes)", label, data.len());
    Ok((data, filename, casc))
}

fn chunk_label(tag: &[u8; 4], size: usize) -> String {
    let name = String::from_utf8_lossy(tag);
    match tag {
        b"SFID" => format!("SFID: {} skin file IDs", size / 4),
        b"TXID" => format!("TXID: {} texture file IDs", size / 4),
        b"AFID" => format!("AFID: {} animation file IDs", size / 8),
        _ => format!("{name}: {size} bytes"),
    }
}

/// Whether a mip of `mip_size` bytes could hold an image this large at the
/// smallest block size, 8 bytes for every 4 by 4 pixels.
fn mip_fits(width: u32, height: u32, mip_size: usize) -> bool {
    let blocks = u64::from(width.div_ceil(4)).checked_mul(u64::from(height.div_ceil(4)));
    blocks
        .and_then(|b| b.checked_mul(8))
        .is_some_and(|need| u64::try_from(mip_size).is_ok_and(|have| need <= have))
}

#[cfg(test)]
mod texture_de_tests {
    use super::*;

    /// A header of 44 bytes with the given size and no pixel data.
    fn header(width: u32, height: u32) -> Vec<u8> {
        let mut b = vec![0u8; 0x2C];
        b[..4].copy_from_slice(b"<DE(");
        b[0x08..0x0C].copy_from_slice(&width.to_le_bytes());
        b[0x0C..0x10].copy_from_slice(&height.to_le_bytes());
        b[0x1C..0x20].copy_from_slice(&1u32.to_le_bytes());
        b
    }

    #[test]
    fn a_size_the_file_cannot_back_is_reported_without_a_panic() {
        assert!(inspect_texture_de(&header(u32::MAX, u32::MAX)).is_ok());
    }

    #[test]
    fn a_mip_too_small_for_its_size_is_not_decoded() {
        assert!(!mip_fits(0x10000, 0x10000, 0));
        assert!(!mip_fits(u32::MAX, u32::MAX, 1 << 40));
        assert!(mip_fits(4, 4, 8));
        assert!(mip_fits(8, 8, 64));
    }
}
