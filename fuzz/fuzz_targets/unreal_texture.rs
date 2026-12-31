#![no_main]
use libfuzzer_sys::fuzz_target;
use rustydemon_unreal::Texture;

fuzz_target!(|data: &[u8]| {
    // Names a real texture's data refers to, so the reader gets past the
    // properties and into the mips.
    let names: Vec<String> = [
        "None",
        "PF_DXT5",
        "StructProperty",
        "IntProperty",
        "BoolProperty",
        "ByteProperty",
        "ArrayProperty",
        "MapProperty",
    ]
    .map(String::from)
    .to_vec();
    if let Ok(texture) = Texture::parse(&names, data) {
        for mip in &texture.mips {
            let _ = texture.bytes(mip, data, Some(data));
        }
    }
});
