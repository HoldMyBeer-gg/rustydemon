#![no_main]
use libfuzzer_sys::fuzz_target;
use rustydemon_frostbite::mesh::MeshSet;

// The first eight bytes are the resource's meta, the rest the resource.
// The resource also stands in for a level's chunk, so the vertex and index
// readers are given offsets that came from the same bytes.
fuzz_target!(|data: &[u8]| {
    let Some((meta, res)) = data.split_first_chunk::<8>() else {
        return;
    };
    let Ok(mesh) = MeshSet::parse(res, meta) else {
        return;
    };
    for lod in &mesh.lods {
        let chunk = match &lod.inline {
            Some(range) => res.get(range.clone()).unwrap_or(res),
            None => res,
        };
        for section in &lod.sections {
            let _ = section.positions(chunk);
            let _ = section.uvs(chunk);
            for element in &section.elements {
                let _ = section.attribute(chunk, element.usage);
            }
            let _ = lod.indices(section, chunk);
        }
    }
});
