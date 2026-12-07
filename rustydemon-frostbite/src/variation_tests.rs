use super::*;
use crate::ebx::{Ebx, Import, Instance, Object, Value};

const MESH: [u8; 16] = [0x11; 16];
const OTHER_MESH: [u8; 16] = [0x22; 16];
const DIFFUSE: [u8; 16] = [0xD1; 16];
const NORMAL: [u8; 16] = [0xD2; 16];
const PATTERN: [u8; 16] = [0xD3; 16];

fn object(type_name: &str, fields: Vec<(&str, Value)>) -> Value {
    Value::Object(Object {
        type_name: type_name.into(),
        fields: fields.into_iter().map(|(n, v)| (n.to_owned(), v)).collect(),
    })
}

fn parameter(name: &str, value: Value) -> Value {
    object(
        "TextureShaderParameter",
        vec![
            ("ParameterName", Value::String(name.into())),
            ("Value", value),
        ],
    )
}

fn material(parameters: Vec<Value>) -> Value {
    object(
        "MeshVariationDatabaseMaterial",
        vec![("TextureParameters", Value::Array(parameters))],
    )
}

fn entry(mesh: usize, materials: Vec<Value>) -> Value {
    object(
        "MeshVariationDatabaseEntry",
        vec![
            ("Mesh", Value::Import(mesh)),
            ("Materials", Value::Array(materials)),
        ],
    )
}

/// A database of three entries: the mesh bare, the mesh dressed, and
/// another mesh.  Imports: 0 the mesh, 1 the other, then the textures.
fn database() -> Ebx {
    let imports = [MESH, OTHER_MESH, DIFFUSE, NORMAL, PATTERN]
        .map(|file| Import {
            file,
            instance: [0; 16],
        })
        .to_vec();
    let dressed = entry(
        0,
        vec![
            material(vec![
                parameter("PatternRDiffuse", Value::Import(4)),
                parameter("Diffuse", Value::Import(2)),
                parameter("Normal", Value::Import(3)),
                parameter("Tint", Value::Null),
            ]),
            material(vec![parameter("D1_Diffuse", Value::Import(2))]),
        ],
    );
    let entries = vec![
        entry(0, vec![material(vec![]), material(vec![])]),
        dressed,
        entry(
            1,
            vec![material(vec![parameter("Diffuse", Value::Import(3))])],
        ),
    ];
    Ebx {
        guid: [0xDB; 16],
        imports,
        instances: vec![Instance {
            guid: Some([1; 16]),
            object: Object {
                type_name: "MeshVariationDatabase".into(),
                fields: vec![("Entries".into(), Value::Array(entries))],
            },
        }],
    }
}

#[test]
fn a_meshs_entries_come_back_with_their_textures() {
    let looks = looks(&database(), &MESH);
    assert_eq!(
        looks.len(),
        2,
        "both entries for the mesh, not the other mesh's"
    );
    assert!(looks[0].iter().all(|m| m.textures.is_empty()));
    let dressed = &looks[1];
    assert_eq!(dressed.len(), 2);
    assert_eq!(
        dressed[0].textures,
        [
            ("PatternRDiffuse".to_owned(), PATTERN),
            ("Diffuse".to_owned(), DIFFUSE),
            ("Normal".to_owned(), NORMAL),
        ],
        "a parameter pointing at nothing is left out"
    );
}

#[test]
fn a_mesh_the_database_does_not_hold_has_no_entries() {
    assert!(looks(&database(), &[0x99; 16]).is_empty());
}

#[test]
fn the_colour_texture_is_picked_over_the_cloth_patterns() {
    let looks = looks(&database(), &MESH);
    assert_eq!(looks[1][0].diffuse(), Some(DIFFUSE));
    assert_eq!(looks[1][1].diffuse(), Some(DIFFUSE), "D1_Diffuse counts");
    assert_eq!(looks[0][0].diffuse(), None);
    let only_pattern = MaterialLook {
        textures: vec![("PatternGDiffuse".into(), PATTERN)],
    };
    assert_eq!(only_pattern.diffuse(), None);
}

#[test]
fn the_first_entry_with_textures_is_the_one_to_show() {
    let all = looks(&database(), &MESH);
    assert_eq!(dressed(&all), Some(&all[1]));
    assert_eq!(dressed(&all[..1]), None);
}

#[test]
fn a_file_that_is_not_a_database_has_no_entries() {
    let mut db = database();
    db.instances[0].object.fields.clear();
    assert!(looks(&db, &MESH).is_empty());
    db.instances.clear();
    assert!(looks(&db, &MESH).is_empty());
}

/// Lashes name their colour slot without an underscore.
#[test]
fn any_other_diffuse_slot_counts_when_it_is_not_a_pattern() {
    let lashes = MaterialLook {
        textures: vec![
            ("PatternRDiffuse".into(), PATTERN),
            ("EyeLashDiffuse".into(), DIFFUSE),
        ],
    };
    assert_eq!(lashes.diffuse(), Some(DIFFUSE));
    let both = MaterialLook {
        textures: vec![
            ("EyeLashDiffuse".into(), NORMAL),
            ("Diffuse".into(), DIFFUSE),
        ],
    };
    assert_eq!(both.diffuse(), Some(DIFFUSE), "the plain slot wins");
}
