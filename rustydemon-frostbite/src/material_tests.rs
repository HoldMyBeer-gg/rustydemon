use super::*;
use crate::ebx::{Ebx, Instance, Object, Value};

fn object(type_name: &str, fields: Vec<(&str, Value)>) -> Object {
    Object {
        type_name: type_name.into(),
        fields: fields.into_iter().map(|(n, v)| (n.to_owned(), v)).collect(),
    }
}

fn vector(name: &str, v: [f64; 4]) -> Value {
    let value = object(
        "Vec4",
        vec![
            ("x", Value::Float(v[0])),
            ("y", Value::Float(v[1])),
            ("z", Value::Float(v[2])),
            ("w", Value::Float(v[3])),
        ],
    );
    Value::Object(object(
        "VectorShaderParameter",
        vec![
            ("ParameterName", Value::String(name.into())),
            ("Value", Value::Object(value)),
        ],
    ))
}

fn material(vectors: Vec<Value>) -> Instance {
    let shader = object(
        "SurfaceShaderInstanceDataStruct",
        vec![("VectorParameters", Value::Array(vectors))],
    );
    Instance {
        guid: None,
        object: object("MeshMaterial", vec![("Shader", Value::Object(shader))]),
    }
}

/// A mesh whose materials sit in the file out of order: the mesh lists
/// instance 2 first, then instance 1.
fn mesh() -> Ebx {
    let root = object(
        "SkinnedMeshAsset",
        vec![(
            "Materials",
            Value::Array(vec![Value::Instance(2), Value::Instance(1), Value::Null]),
        )],
    );
    Ebx {
        guid: [7; 16],
        imports: Vec::new(),
        instances: vec![
            Instance {
                guid: Some([1; 16]),
                object: root,
            },
            material(vec![vector("LashColor", [0.25, 0.5, 0.75, 0.0])]),
            material(vec![
                vector("TintColor1", [0.1, 0.2, 0.3, 0.0]),
                vector("TintColor2", [1.0, 1.0, 1.0, 0.0]),
            ]),
        ],
    }
}

#[test]
fn colour_parameters_come_back_in_the_meshs_material_order() {
    let materials = vectors(&mesh());
    assert_eq!(materials.len(), 3);
    assert_eq!(materials[0].len(), 2);
    assert_eq!(materials[0][0].0, "TintColor1");
    assert_eq!(materials[0][0].1, [0.1, 0.2, 0.3, 0.0]);
    assert_eq!(
        materials[1],
        [("LashColor".to_owned(), [0.25, 0.5, 0.75, 0.0])]
    );
    assert!(materials[2].is_empty(), "a material that points at nothing");
}

#[test]
fn a_file_that_is_not_a_mesh_has_no_materials() {
    let mut e = mesh();
    e.instances[0].object.fields.clear();
    assert!(vectors(&e).is_empty());
    e.instances.clear();
    assert!(vectors(&e).is_empty());
}

#[test]
fn a_parameter_is_found_by_name() {
    let materials = vectors(&mesh());
    assert_eq!(
        find(&materials[0], "TintColor2"),
        Some([1.0, 1.0, 1.0, 0.0])
    );
    assert_eq!(find(&materials[0], "TintColor3"), None);
}
