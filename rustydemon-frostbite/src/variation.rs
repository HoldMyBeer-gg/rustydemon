//! Mesh variation databases: which textures a mesh wears.
//!
//! A character's mesh does not name its textures.  Each level and bundle
//! carries a `MeshVariationDatabase` asset whose entries pair a mesh with,
//! for each of its materials, the textures to put in the shader's slots:
//!
//! ```text
//! MeshVariationDatabase
//!   Entries[]
//!     Mesh                 -> the mesh asset (an import)
//!     Materials[]          in the order of the mesh's own materials
//!       TextureParameters[]
//!         ParameterName    "Diffuse", "Normal", "Tint", ...
//!         Value            -> a texture asset (an import), or nothing
//! ```
//!
//! A mesh can have several entries, one per variation, and many carry no
//! textures at all.

use crate::ebx::{Ebx, Value};

#[cfg(test)]
#[path = "variation_tests.rs"]
mod tests;

/// The textures one material of a mesh wears.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MaterialLook {
    /// Shader slot name and the texture asset's file id, in file order.
    pub textures: Vec<(String, [u8; 16])>,
}

impl MaterialLook {
    /// The texture that gives the material its colour.
    ///
    /// The slot is `Diffuse`, or ends `_Diffuse` (`D1_Diffuse` on skin),
    /// or failing those is any other diffuse slot (`EyeLashDiffuse`).
    /// The `Pattern?Diffuse` slots are tiling cloth weaves, not the colour.
    pub fn diffuse(&self) -> Option<[u8; 16]> {
        let pick = |wanted: &dyn Fn(&str) -> bool| {
            self.textures
                .iter()
                .find(|(name, _)| wanted(name))
                .map(|(_, id)| *id)
        };
        pick(&|name| name == "Diffuse" || name.ends_with("_Diffuse"))
            .or_else(|| pick(&|name| name.contains("Diffuse") && !name.starts_with("Pattern")))
    }
}

/// Every entry a database holds for the mesh with this file id: for each,
/// its materials in order.
pub fn looks(db: &Ebx, mesh_file: &[u8; 16]) -> Vec<Vec<MaterialLook>> {
    let file_of = |v: &Value| match v {
        Value::Import(i) => db.imports.get(*i).map(|import| import.file),
        _ => None,
    };
    let entries = db
        .instances
        .first()
        .and_then(|i| i.object.get("Entries"))
        .and_then(Value::as_array)
        .unwrap_or(&[]);
    entries
        .iter()
        .filter_map(Value::as_object)
        .filter(|e| e.get("Mesh").and_then(file_of).as_ref() == Some(mesh_file))
        .map(|e| {
            let materials = e.get("Materials").and_then(Value::as_array).unwrap_or(&[]);
            materials
                .iter()
                .map(|m| {
                    let parameters = m
                        .as_object()
                        .and_then(|m| m.get("TextureParameters"))
                        .and_then(Value::as_array)
                        .unwrap_or(&[]);
                    MaterialLook {
                        textures: parameters
                            .iter()
                            .filter_map(Value::as_object)
                            .filter_map(|p| {
                                let name = p.get("ParameterName")?.as_str()?;
                                Some((name.to_owned(), p.get("Value").and_then(file_of)?))
                            })
                            .collect(),
                    }
                })
                .collect()
        })
        .collect()
}

/// The entry to show when no variation is asked for: the first that
/// carries any texture.
pub fn dressed(looks: &[Vec<MaterialLook>]) -> Option<&Vec<MaterialLook>> {
    looks
        .iter()
        .find(|materials| materials.iter().any(|m| !m.textures.is_empty()))
}
