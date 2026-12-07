//! A mesh's materials, from the mesh's own asset description.
//!
//! ```text
//! SkinnedMeshAsset (or another mesh asset)
//!   Materials[]            -> MeshMaterial instances of the same file
//! MeshMaterial
//!   Shader
//!     VectorParameters[]
//!       ParameterName      "TintColor1", "hairColor", "LashColor", ...
//!       Value              x y z w
//! ```
//!
//! Colours here are linear, not sRGB.  Which textures a material wears is
//! not here; see [`crate::variation`].

use crate::ebx::{Ebx, Value};

#[cfg(test)]
#[path = "material_tests.rs"]
mod tests;

/// A named four-number shader parameter.
pub type Vector = (String, [f32; 4]);

/// Each material's vector parameters, in the order the mesh lists its
/// materials (the order sections number them by).
pub fn vectors(mesh: &Ebx) -> Vec<Vec<Vector>> {
    let materials = mesh
        .instances
        .first()
        .and_then(|i| i.object.get("Materials"))
        .and_then(Value::as_array)
        .unwrap_or(&[]);
    materials
        .iter()
        .map(|m| {
            let Value::Instance(i) = m else {
                return Vec::new();
            };
            let parameters = mesh
                .instances
                .get(*i)
                .and_then(|inst| inst.object.get("Shader"))
                .and_then(Value::as_object)
                .and_then(|shader| shader.get("VectorParameters"))
                .and_then(Value::as_array)
                .unwrap_or(&[]);
            parameters
                .iter()
                .filter_map(Value::as_object)
                .filter_map(|p| {
                    let name = p.get("ParameterName")?.as_str()?;
                    let v = p.get("Value")?.as_object()?;
                    let part = |k: &str| Some(v.get(k)?.as_f64()? as f32);
                    Some((
                        name.to_owned(),
                        [part("x")?, part("y")?, part("z")?, part("w")?],
                    ))
                })
                .collect()
        })
        .collect()
}

/// The parameter with this name.
pub fn find(vectors: &[Vector], name: &str) -> Option<[f32; 4]> {
    vectors.iter().find(|(n, _)| n == name).map(|(_, v)| *v)
}
