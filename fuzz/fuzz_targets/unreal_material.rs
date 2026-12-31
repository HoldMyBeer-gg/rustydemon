#![no_main]
use libfuzzer_sys::fuzz_target;
use rustydemon_unreal::Material;

fuzz_target!(|data: &[u8]| {
    // Names a real material's data refers to, so the reader gets into
    // the array of textures and the structs inside it.
    let names: Vec<String> = [
        "None",
        "Parent",
        "ObjectProperty",
        "TextureParameterValues",
        "ArrayProperty",
        "StructProperty",
        "TextureParameterValue",
        "ParameterInfo",
        "MaterialParameterInfo",
        "Name",
        "NameProperty",
        "ParameterValue",
        "BaseColor",
        "BasePropertyOverrides",
        "MaterialInstanceBasePropertyOverrides",
        "bOverride_BlendMode",
        "BoolProperty",
        "BlendMode",
        "ByteProperty",
        "EBlendMode",
        "BLEND_Translucent",
    ]
    .map(String::from)
    .to_vec();
    let _ = Material::parse(&names, data);
});
