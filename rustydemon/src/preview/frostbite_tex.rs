//! Frostbite texture resources (Dragon Age: Inquisition).
//!
//! The resource is a small header naming the chunk that holds the pixels,
//! so the preview fetches that chunk and reads the two as one DDS file.

use std::sync::Arc;

use rustydemon_frostbite::texture::TextureHeader;
use rustydemon_lib::root::frostbite::chunk_path;

use super::{dds, ExportAction, PreviewOutput, PreviewPlugin, SiblingFetcher};

/// The resource and its chunk as a DDS file, or why not.
fn to_dds(res: &[u8], siblings: &SiblingFetcher<'_>) -> Result<(TextureHeader, Vec<u8>), String> {
    let header = TextureHeader::parse(res).map_err(|e| e.to_string())?;
    let path = chunk_path(&header.chunk);
    let chunk = (siblings.by_name)(&path)
        .ok_or_else(|| format!("its pixels are in {path}, which could not be read"))?;
    let file = header.to_dds(&chunk).map_err(|e| e.to_string())?;
    Ok((header, file))
}

pub struct FrostbiteTexturePreview;

impl PreviewPlugin for FrostbiteTexturePreview {
    fn name(&self) -> &str {
        "Frostbite texture"
    }

    fn family(&self) -> super::Family {
        super::Family::Frostbite
    }

    fn can_preview(&self, filename: &str, _data: &[u8]) -> bool {
        filename.ends_with(".Texture")
    }

    fn build(
        &self,
        _filename: &str,
        data: &[u8],
        ctx: &egui::Context,
        siblings: &SiblingFetcher<'_>,
    ) -> PreviewOutput {
        let mut out = PreviewOutput::new();
        let decoded = to_dds(data, siblings)
            .and_then(|(header, file)| Ok((header, dds::decode(&file)?, file)));
        match decoded {
            Ok((header, img, file)) => {
                let size = [img.width as usize, img.height as usize];
                out.texture = Some(ctx.load_texture(
                    "frostbite_texture",
                    egui::ColorImage::from_rgba_unmultiplied(size, &img.rgba),
                    egui::TextureOptions::default(),
                ));
                out.text = Some(format!(
                    "Frostbite texture {}×{}, {}, {} mip{}\nGroup: {}",
                    img.width,
                    img.height,
                    img.format,
                    header.mips,
                    if header.mips == 1 { "" } else { "s" },
                    header.group
                ));
                // The exports are built from the pixels found here: the
                // bytes an export is handed are the bare resource.
                let (rgba, w, h) = (Arc::new(img.rgba.clone()), img.width, img.height);
                out.texture_pixels = Some((img.rgba, w, h));
                out.extra_exports.push(ExportAction {
                    label: "Export As PNG",
                    default_extension: "png",
                    filter_name: "PNG image",
                    build: Arc::new(move |_, _| super::encode_png(&rgba, w, h)),
                });
                let file = Arc::new(file);
                out.extra_exports.push(ExportAction {
                    label: "Export As DDS",
                    default_extension: "dds",
                    filter_name: "DDS texture",
                    build: Arc::new(move |_, _| Ok(file.to_vec())),
                });
            }
            Err(e) => {
                out.text = Some(format!("Frostbite texture\n\nCould not decode it: {e}"));
            }
        }
        out
    }
}
