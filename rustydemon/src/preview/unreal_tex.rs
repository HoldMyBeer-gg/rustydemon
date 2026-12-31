//! 2D textures of Unreal Engine games.
//!
//! A texture is a package in two or three files: the `.uasset` header
//! this is handed, the `.uexp` file that holds the object, and for a big
//! texture a `.ubulk` file with its biggest mips.

use std::sync::Arc;

use rustydemon_unreal::{texture::Place, Mip, Package, Texture};

use super::{ExportAction, PreviewOutput, PreviewPlugin, SiblingFetcher};

const CLASS: &str = "Texture2D";
/// A mip wider or taller than this is passed over for a smaller one: the
/// pixels of one of 16384 a side would take gigabytes.
const MAX_SIDE: u32 = 8192;

/// A file beside the header: the same path with another extension.
pub(super) fn beside(filename: &str, extension: &str) -> String {
    let stem = filename.strip_suffix(".uasset").unwrap_or(filename);
    format!("{stem}.{extension}")
}

/// Bytes each block of 4 by 4 pixels takes, and what decodes them.
type BlockDecoder = fn(&[u8], usize, usize, &mut [u32]) -> Result<(), &'static str>;

fn blocks(format: &str) -> Option<(usize, BlockDecoder)> {
    Some(match format {
        "PF_DXT1" => (8, texture2ddecoder::decode_bc1),
        "PF_DXT5" => (16, texture2ddecoder::decode_bc3),
        "PF_BC4" => (8, texture2ddecoder::decode_bc4),
        "PF_BC5" => (16, texture2ddecoder::decode_bc5),
        "PF_BC7" => (16, texture2ddecoder::decode_bc7),
        _ => return None,
    })
}

/// A mip's bytes as RGBA pixels.
fn pixels(format: &str, w: usize, h: usize, bytes: &[u8]) -> Result<Vec<u8>, String> {
    let short = |need: usize| {
        format!(
            "a mip of {w}×{h} needs {need} bytes and has {}",
            bytes.len()
        )
    };
    let count = w.checked_mul(h).ok_or("a mip's size overflows")?;
    match format {
        "PF_B8G8R8A8" => {
            let need = count.checked_mul(4).ok_or("a mip's size overflows")?;
            let raw = bytes.get(..need).ok_or_else(|| short(need))?;
            let (stored, _) = raw.as_chunks::<4>();
            Ok(stored
                .iter()
                .flat_map(|&[b, g, r, a]| [r, g, b, a])
                .collect())
        }
        "PF_G8" => {
            let raw = bytes.get(..count).ok_or_else(|| short(count))?;
            Ok(raw.iter().flat_map(|&g| [g, g, g, 255]).collect())
        }
        _ => {
            let (each, decode) =
                blocks(format).ok_or_else(|| format!("pixels in {format} are not shown yet"))?;
            // Whole blocks are stored, so a side is rounded up to 4.
            let (bw, bh) = (w.div_ceil(4), h.div_ceil(4));
            let need = bw
                .checked_mul(bh)
                .and_then(|n| n.checked_mul(each))
                .ok_or("a mip's size overflows")?;
            let raw = bytes.get(..need).ok_or_else(|| short(need))?;
            let (pw, ph) = (bw.saturating_mul(4), bh.saturating_mul(4));
            let mut out = vec![0u32; pw.saturating_mul(ph)];
            decode(raw, pw, ph, &mut out)?;
            let mut rgba = Vec::with_capacity(count.saturating_mul(4));
            for row in out.chunks_exact(pw.max(1)).take(h) {
                for p in row.iter().take(w) {
                    let [b, g, r, a] = p.to_le_bytes();
                    rgba.extend_from_slice(&[r, g, b, a]);
                }
            }
            Ok(rgba)
        }
    }
}

/// A picture small enough to draw: `rgba` with pixels left out so that
/// neither side is over `limit`, and its new size.
pub fn thinned(rgba: &[u8], w: usize, h: usize, limit: usize) -> (Vec<u8>, usize, usize) {
    if limit == 0 || w == 0 || h == 0 {
        return (Vec::new(), 0, 0);
    }
    // Keep one pixel of every `step` each way.
    let step = w.max(h).div_ceil(limit).max(1);
    let (thin_w, thin_h) = (w.div_ceil(step), h.div_ceil(step));
    let (stored, _) = rgba.as_chunks::<4>();
    let mut out = Vec::with_capacity(thin_w.saturating_mul(thin_h).saturating_mul(4));
    for row in stored.chunks(w).step_by(step).take(thin_h) {
        // A last row cut short is filled out, so the size stays true.
        for x in (0..w).step_by(step) {
            out.extend_from_slice(row.get(x).unwrap_or(&[0; 4]));
        }
    }
    out.resize(thin_w.saturating_mul(thin_h).saturating_mul(4), 0);
    (out, thin_w, thin_h)
}

/// What the panel shows of a texture.
pub(super) struct Shown {
    pub texture: Texture,
    pub mip: Mip,
    pub rgba: Vec<u8>,
}

/// The biggest mip of a texture that can be read, from its header file
/// and a way to read the files beside it.
pub(super) fn show(
    filename: &str,
    header: &[u8],
    by_name: &dyn Fn(&str) -> Option<Vec<u8>>,
) -> Result<Shown, String> {
    let package = Package::parse(header).map_err(|e| e.to_string())?;
    let export = package
        .exports
        .iter()
        .find(|e| package.class_of(e) == Some(CLASS))
        .ok_or("the package holds no texture")?;
    let second_path = beside(filename, "uexp");
    let second = by_name(&second_path)
        .ok_or_else(|| format!("its data is in {second_path}, which could not be read"))?;
    let data = package.data(export, &second).map_err(|e| e.to_string())?;
    let texture = Texture::parse(&package.names, data).map_err(|e| e.to_string())?;

    // The other files are fetched once, and only if a mip is in them.
    let mut bulk: Option<Option<Vec<u8>>> = None;
    let mut optional: Option<Option<Vec<u8>>> = None;
    let mut why = String::from("the texture has no mips");
    for mip in &texture.mips {
        if mip.width > MAX_SIDE || mip.height > MAX_SIDE {
            why = format!("a mip of {}×{} is too big to show", mip.width, mip.height);
            continue;
        }
        let other = match mip.place {
            Place::Inline { .. } => None,
            Place::Bulk { .. } => bulk
                .get_or_insert_with(|| by_name(&beside(filename, "ubulk")))
                .as_deref(),
            Place::Optional { .. } => optional
                .get_or_insert_with(|| by_name(&beside(filename, "uptnl")))
                .as_deref(),
        };
        let bytes = match texture.bytes(mip, data, other) {
            Ok(bytes) => bytes,
            Err(e) => {
                why = e.to_string();
                continue;
            }
        };
        // A format or a short mip is the same for every mip: say it.
        let rgba = pixels(
            &texture.format,
            mip.width as usize,
            mip.height as usize,
            bytes,
        )?;
        return Ok(Shown {
            mip: mip.clone(),
            texture,
            rgba,
        });
    }
    Err(why)
}

pub struct UnrealTexturePreview;

impl PreviewPlugin for UnrealTexturePreview {
    fn name(&self) -> &str {
        "Unreal texture"
    }

    fn family(&self) -> super::Family {
        super::Family::Unreal
    }

    fn can_preview(&self, filename: &str, data: &[u8]) -> bool {
        filename.ends_with(".uasset")
            && Package::parse(data)
                .is_ok_and(|p| p.exports.iter().any(|e| p.class_of(e) == Some(CLASS)))
    }

    fn build(
        &self,
        filename: &str,
        data: &[u8],
        ctx: &egui::Context,
        siblings: &SiblingFetcher<'_>,
    ) -> PreviewOutput {
        let mut out = PreviewOutput::new();
        match show(filename, data, siblings.by_name) {
            Ok(Shown { texture, mip, rgba }) => {
                let (w, h) = (mip.width, mip.height);
                // The window draws pictures up to a size its graphics card
                // sets.  A bigger one is thinned for the screen only.
                let limit = ctx.input(|i| i.max_texture_side);
                let (drawn, dw, dh) = thinned(&rgba, w as usize, h as usize, limit);
                out.texture = Some(ctx.load_texture(
                    "unreal_texture",
                    egui::ColorImage::from_rgba_unmultiplied([dw, dh], &drawn),
                    egui::TextureOptions::default(),
                ));
                let mips = texture.mips.len();
                let mut text = format!(
                    "Unreal texture {}×{}, {}, {mips} mip{}",
                    texture.width,
                    texture.height,
                    texture.format,
                    if mips == 1 { "" } else { "s" },
                );
                if (w, h) != (texture.width, texture.height) {
                    text.push_str(&format!(
                        "\nShown at {w}×{h}, the biggest mip that could be read"
                    ));
                }
                out.text = Some(text);
                let shared = Arc::new(rgba.clone());
                out.texture_pixels = Some((rgba, w, h));
                out.extra_exports.push(ExportAction {
                    label: "Export As PNG",
                    default_extension: "png",
                    filter_name: "PNG image",
                    build: Arc::new(move |_, _| super::encode_png(&shared, w, h)),
                });
            }
            Err(e) => {
                out.text = Some(format!("Unreal texture\n\nCould not show it: {e}"));
            }
        }
        out
    }
}
