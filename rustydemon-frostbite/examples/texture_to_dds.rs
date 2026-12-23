//! Write a texture resource out as a DDS file.
//!
//! ```text
//! cargo run --release -p rustydemon-frostbite --example texture_to_dds -- <game folder> <texture name> <out.dds>
//! ```

use rustydemon_frostbite::{texture::TextureHeader, Archive};

const TEXTURE: u32 = 0x5C49_54A6;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [root, name, out] = args.as_slice() else {
        return Err("give the game folder, a texture name and an output path".into());
    };
    let archive = Archive::open(root)?;
    let header = TextureHeader::parse(&archive.read_res(name, TEXTURE)?)?;
    let chunk = archive.read_chunk(&header.chunk)?;
    std::fs::write(out, header.to_dds(&chunk)?)?;
    println!(
        "{}x{} {} with {} mips, {} bytes of pixels",
        header.width,
        header.height,
        header.format_name().unwrap_or("?"),
        header.mips,
        chunk.len()
    );
    Ok(())
}
