#![no_main]
use libfuzzer_sys::fuzz_target;
use rustydemon_unreal::SkeletalMesh;

fuzz_target!(|data: &[u8]| {
    // Names a real mesh's data refers to, so the reader gets past the
    // properties and into the bones and buffers.
    let names: Vec<String> = [
        "None",
        "Root",
        "StructProperty",
        "IntProperty",
        "BoolProperty",
        "ByteProperty",
        "ArrayProperty",
        "MapProperty",
    ]
    .map(String::from)
    .to_vec();
    if let Ok(mesh) = SkeletalMesh::parse(&names, data) {
        // What is read holds together.
        for lod in &mesh.lods {
            let n = lod.positions.len();
            assert!(lod.indices.iter().all(|i| (*i as usize) < n));
            assert_eq!((lod.normals.len(), lod.uvs.len(), lod.weights.len()), (n, n, n));
            for s in &lod.sections {
                assert!(s.first_index + s.triangles * 3 <= lod.indices.len());
                assert!(s.first_vertex + s.vertices <= n);
                assert!(s.material < mesh.materials.len());
                assert!(s.bone_map.iter().all(|b| usize::from(*b) < mesh.bones.len()));
            }
        }
        for (at, bone) in mesh.bones.iter().enumerate() {
            assert!(bone.parent.is_none_or(|p| p < at));
        }
    }
});
