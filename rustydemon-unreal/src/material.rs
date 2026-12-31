//! A `MaterialInstanceConstant` object: the material it is made from and
//! the textures it sets.
//!
//! Both are among the object's [`properties`](mod@crate::properties).
//! `Parent` is an object.  `TextureParameterValues` is an array of
//! structs:
//!
//! ```text
//! i32   count
//!       a property tag for the elements: the array's name, the name
//!       StructProperty, a size and an index, the struct's name, a
//!       16-byte id and the flag for another id
//!       then for each element a list of properties:
//!         ParameterInfo    a struct, itself a list with a `Name`
//!         ParameterValue   the texture, an object
//! ```
//!
//! `BasePropertyOverrides` is a struct, a list of properties.  When its
//! `bOverride_BlendMode` is set, its `BlendMode` names how the material
//! is laid over what is behind it.

use crate::{bytes::Bytes, package, properties, PakError};

/// The most textures one material is read with.
pub const MAX_TEXTURES: usize = 256;

/// A texture a material sets.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TextureParameter {
    /// What the material calls it, such as `BaseColor`.
    pub name: String,
    /// The texture, numbered as the [`package`](mod@crate::package) docs
    /// say: below zero for an import, zero for none.
    pub texture: i32,
}

/// A material made from another, with its own textures.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Material {
    /// The material this one is made from, numbered like a texture.
    pub parent: i32,
    pub textures: Vec<TextureParameter>,
    /// How it is laid over what is behind it, such as
    /// `BLEND_Translucent`, when it says so itself.  `None` leaves that
    /// to the material it is made from.
    pub blend: Option<String>,
}

fn bad(what: &str) -> PakError {
    PakError::Malformed(what.into())
}

/// An object a property is set to.
fn object(value: &[u8]) -> Result<i32, PakError> {
    let bytes: [u8; 4] = value
        .try_into()
        .map_err(|_| bad("an object of the wrong size"))?;
    Ok(i32::from_le_bytes(bytes))
}

impl Material {
    /// Read a material from its object's data, with the package's names.
    pub fn parse(names: &[String], data: &[u8]) -> Result<Material, PakError> {
        let mut material = Material::default();
        for property in properties::of(names, data)? {
            match (property.name.as_str(), property.kind.as_str()) {
                ("Parent", "ObjectProperty") => material.parent = object(property.value)?,
                ("TextureParameterValues", "ArrayProperty") => {
                    material.textures = textures(names, property.value)?;
                }
                ("BasePropertyOverrides", "StructProperty") => {
                    let (mut overrides, mut mode) = (false, None);
                    for inner in properties::of(names, property.value)? {
                        match (inner.name.as_str(), inner.kind.as_str()) {
                            ("bOverride_BlendMode", "BoolProperty") => {
                                overrides = inner.value != [0];
                            }
                            ("BlendMode", "ByteProperty" | "EnumProperty") => {
                                mode = Some(package::name(names, &mut Bytes::new(inner.value))?);
                            }
                            _ => {}
                        }
                    }
                    material.blend = mode.filter(|_| overrides);
                }
                _ => {}
            }
        }
        Ok(material)
    }
}

/// The elements of the array of textures.
fn textures(names: &[String], value: &[u8]) -> Result<Vec<TextureParameter>, PakError> {
    let r = &mut Bytes::new(value);
    let count = usize::try_from(r.i32()?).map_err(|_| bad("a count of textures below zero"))?;
    if count > MAX_TEXTURES {
        return Err(bad("more textures than a material is read with"));
    }
    // The tag for the elements.
    package::name(names, r)?;
    if package::name(names, r)? != "StructProperty" {
        return Err(bad("textures that are not structs"));
    }
    r.take(8)?;
    package::name(names, r)?;
    r.take(16)?;
    if r.take(1)? != [0] {
        r.take(16)?;
    }
    let mut out = Vec::with_capacity(count);
    for _ in 0..count {
        let (mut name, mut texture) = (None, None);
        for property in properties::read(names, r)? {
            match (property.name.as_str(), property.kind.as_str()) {
                ("ParameterInfo", "StructProperty") => {
                    for inner in properties::of(names, property.value)? {
                        if inner.name == "Name" && inner.kind == "NameProperty" {
                            name = Some(package::name(names, &mut Bytes::new(inner.value))?);
                        }
                    }
                }
                ("ParameterValue", "ObjectProperty") => texture = Some(object(property.value)?),
                _ => {}
            }
        }
        if let (Some(name), Some(texture)) = (name, texture) {
            out.push(TextureParameter { name, texture });
        }
    }
    Ok(out)
}

/// Builds materials for tests.
#[cfg(any(test, feature = "fixture"))]
#[allow(clippy::arithmetic_side_effects, clippy::indexing_slicing)]
pub mod fixture {
    use crate::properties::fixture::{name, property};

    /// The names a material's data refers to, the parameters' own after
    /// them.
    pub const NAMES: [&str; 12] = [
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
    ];

    fn at(n: &str) -> i32 {
        NAMES.iter().position(|x| *x == n).unwrap() as i32
    }

    fn of_struct(n: &str) -> Vec<u8> {
        [name(at(n)), vec![0; 16]].concat()
    }

    /// One element: the parameter's name by its place in the names, and
    /// its texture.
    pub fn element(parameter: i32, texture: i32) -> Vec<u8> {
        let mut info = property(at("Name"), at("NameProperty"), &[], &name(parameter));
        info.extend(name(0));
        let mut out = property(
            at("ParameterInfo"),
            at("StructProperty"),
            &of_struct("MaterialParameterInfo"),
            &info,
        );
        out.extend(property(
            at("ParameterValue"),
            at("ObjectProperty"),
            &[],
            &texture.to_le_bytes(),
        ));
        out.extend(name(0));
        out
    }

    /// The value of the array: a count, the tag for the elements, and
    /// the elements.
    pub fn array(count: i32, elements: &[Vec<u8>]) -> Vec<u8> {
        let body = elements.concat();
        let mut out = count.to_le_bytes().to_vec();
        out.extend(name(at("TextureParameterValues")));
        out.extend(name(at("StructProperty")));
        out.extend((body.len() as i32).to_le_bytes());
        out.extend(0i32.to_le_bytes());
        out.extend(of_struct("TextureParameterValue"));
        out.push(0);
        out.extend(body);
        out
    }

    /// A material's data and the names it refers to.  Each texture is a
    /// parameter's name and the object it is set to.
    pub fn material(parent: Option<i32>, textures: &[(&str, i32)]) -> (Vec<String>, Vec<u8>) {
        material_blending(parent, textures, None)
    }

    /// A material that names a blend mode, and says whether the mode
    /// overrides the one of the material it is made from.
    pub fn material_blending(
        parent: Option<i32>,
        textures: &[(&str, i32)],
        blend: Option<(&str, bool)>,
    ) -> (Vec<String>, Vec<u8>) {
        let mut names: Vec<String> = NAMES.map(String::from).to_vec();
        let mut elements = Vec::new();
        for (parameter, texture) in textures {
            elements.push(element(names.len() as i32, *texture));
            names.push(parameter.to_string());
        }
        let mut data = Vec::new();
        if let Some(parent) = parent {
            data.extend(property(
                at("Parent"),
                at("ObjectProperty"),
                &[],
                &parent.to_le_bytes(),
            ));
        }
        if !textures.is_empty() {
            data.extend(property(
                at("TextureParameterValues"),
                at("ArrayProperty"),
                &name(at("StructProperty")),
                &array(elements.len() as i32, &elements),
            ));
        }
        if let Some((mode, overrides)) = blend {
            let n = names.len() as i32;
            names.extend(
                [
                    "BasePropertyOverrides",
                    "MaterialInstanceBasePropertyOverrides",
                    "bOverride_BlendMode",
                    "BoolProperty",
                    "BlendMode",
                    "ByteProperty",
                    "EBlendMode",
                    mode,
                ]
                .map(String::from),
            );
            // A flag keeps its value in its tag.
            let mut inner = property(n + 2, n + 3, &[overrides as u8], &[]);
            inner.extend(property(n + 4, n + 5, &name(n + 6), &name(n + 7)));
            inner.extend(name(0));
            let of = [name(n + 1), vec![0; 16]].concat();
            data.extend(property(n, at("StructProperty"), &of, &inner));
        }
        data.extend(name(0));
        data.extend(0i32.to_le_bytes());
        (names, data)
    }
}

#[cfg(test)]
mod tests {
    use super::fixture::*;
    use super::*;
    use crate::properties::fixture::{name, property};

    fn at(n: &str) -> i32 {
        NAMES.iter().position(|x| *x == n).unwrap() as i32
    }

    #[test]
    fn reads_the_parent_and_the_textures() {
        let (names, data) = material(Some(-3), &[("BaseColor", -56), ("Mask", -57)]);
        assert_eq!(
            Material::parse(&names, &data).unwrap(),
            Material {
                parent: -3,
                textures: vec![
                    TextureParameter {
                        name: "BaseColor".into(),
                        texture: -56
                    },
                    TextureParameter {
                        name: "Mask".into(),
                        texture: -57
                    },
                ],
                blend: None,
            }
        );
    }

    #[test]
    fn reads_the_blend_mode_it_overrides() {
        let (names, data) = material_blending(
            Some(-3),
            &[("BaseColor", -56)],
            Some(("BLEND_Translucent", true)),
        );
        let m = Material::parse(&names, &data).unwrap();
        assert_eq!(m.blend.as_deref(), Some("BLEND_Translucent"));
        assert_eq!(m.textures.len(), 1);
        // A mode it names but does not override is the parent's to say.
        let (names, data) = material_blending(None, &[], Some(("BLEND_Masked", false)));
        assert_eq!(Material::parse(&names, &data).unwrap().blend, None);
        // Cut short anywhere, it is refused.
        let (names, data) = material_blending(None, &[], Some(("BLEND_Masked", true)));
        for len in 0..data.len() - 4 {
            assert!(Material::parse(&names, &data[..len]).is_err(), "{len}");
        }
        for i in 0..data.len() {
            let mut data = data.clone();
            data[i] ^= 0xFF;
            let _ = Material::parse(&names, &data);
        }
    }

    #[test]
    fn a_material_with_neither_reads_as_empty() {
        let (names, data) = material(None, &[]);
        assert_eq!(Material::parse(&names, &data).unwrap(), Material::default());
        let (names, data) = material(Some(7), &[]);
        assert_eq!(Material::parse(&names, &data).unwrap().parent, 7);
    }

    #[test]
    fn data_cut_short_is_refused() {
        let (names, data) = material(Some(-3), &[("BaseColor", -56), ("Mask", -57)]);
        // The last four bytes come after the properties.
        for len in 0..data.len() - 4 {
            assert!(Material::parse(&names, &data[..len]).is_err(), "{len}");
        }
    }

    /// A material whose array holds `value`.
    fn with_array(value: &[u8]) -> (Vec<String>, Vec<u8>) {
        let mut names: Vec<String> = NAMES.map(String::from).to_vec();
        names.push("BaseColor".into());
        let mut data = property(
            at("TextureParameterValues"),
            at("ArrayProperty"),
            &name(at("StructProperty")),
            value,
        );
        data.extend(name(0));
        (names, data)
    }

    #[test]
    fn a_count_that_does_not_fit_is_refused() {
        let one = element(12, -5);
        for count in [-1, 2, 257, i32::MAX] {
            let (names, data) = with_array(&array(count, std::slice::from_ref(&one)));
            assert!(Material::parse(&names, &data).is_err(), "{count}");
        }
        let (names, data) = with_array(&array(1, &[one]));
        assert_eq!(Material::parse(&names, &data).unwrap().textures.len(), 1);
    }

    #[test]
    fn an_element_without_a_name_or_a_texture_is_left_out() {
        let nameless = [
            property(
                at("ParameterValue"),
                at("ObjectProperty"),
                &[],
                &[9, 0, 0, 0],
            ),
            name(0),
        ]
        .concat();
        let whole = element(12, -5);
        let (names, data) = with_array(&array(2, &[nameless, whole]));
        let m = Material::parse(&names, &data).unwrap();
        assert_eq!(m.textures.len(), 1);
        assert_eq!(m.textures[0].texture, -5);
    }

    #[test]
    fn a_parent_or_texture_of_the_wrong_size_is_refused() {
        let mut data = property(at("Parent"), at("ObjectProperty"), &[], &[1, 2, 3]);
        data.extend(name(0));
        let names: Vec<String> = NAMES.map(String::from).to_vec();
        assert!(Material::parse(&names, &data).is_err());
    }

    #[test]
    fn no_changed_byte_makes_it_panic() {
        let (names, whole) = material(Some(-3), &[("BaseColor", -56), ("Mask", -57)]);
        for i in 0..whole.len() {
            for flip in [0x01, 0x80, 0xFF] {
                let mut data = whole.clone();
                data[i] ^= flip;
                let _ = Material::parse(&names, &data);
            }
        }
    }

    /// Tallies the names of the textures that materials of the install
    /// the folder `UNREAL_INSTALL` names set: one material in every
    /// `UNREAL_MATERIAL_STEP` (default 50).  Does nothing when the folder
    /// is not set.
    #[test]
    fn real_materials_are_read() {
        use crate::{Install, Package};
        use std::collections::BTreeMap;
        let Some(root) = std::env::var_os("UNREAL_INSTALL") else {
            return;
        };
        let install = Install::open(std::path::Path::new(&root)).unwrap();
        let step = std::env::var("UNREAL_MATERIAL_STEP")
            .ok()
            .and_then(|s| s.parse().ok())
            .unwrap_or(50);
        let mut parameters: BTreeMap<String, usize> = BTreeMap::new();
        let mut outcomes: BTreeMap<String, usize> = BTreeMap::new();
        let files = install.files();
        let candidates = files.iter().filter(|f| {
            let name = f.file.path.rsplit('/').next().unwrap_or("");
            name.starts_with("MI_") && name.ends_with(".uasset")
        });
        for f in candidates.step_by(step) {
            let read = || -> Result<Option<Material>, PakError> {
                let gone = || PakError::Malformed("a file is missing".into());
                let header = install.read_path(&f.file.path).ok_or_else(gone)??;
                let package = Package::parse(&header)?;
                let Some(export) = package
                    .exports
                    .iter()
                    .find(|e| package.class_of(e) == Some("MaterialInstanceConstant"))
                else {
                    return Ok(None);
                };
                let second = install
                    .read_path(&f.file.path.replace(".uasset", ".uexp"))
                    .ok_or_else(gone)??;
                Material::parse(&package.names, package.data(export, &second)?).map(Some)
            };
            let outcome = match read() {
                Ok(Some(material)) => {
                    for t in &material.textures {
                        *parameters.entry(t.name.clone()).or_default() += 1;
                    }
                    match material.textures.is_empty() {
                        true => "read, no textures of its own".to_string(),
                        false => "read".to_string(),
                    }
                }
                Ok(None) => "not a material instance".to_string(),
                Err(e) => e.to_string(),
            };
            *outcomes.entry(outcome).or_default() += 1;
        }
        for (outcome, n) in &outcomes {
            println!("{n:6}  {outcome}");
        }
        let mut by_count: Vec<_> = parameters.iter().collect();
        by_count.sort_by_key(|(_, n)| std::cmp::Reverse(**n));
        for (name, n) in by_count.iter().take(40) {
            println!("{n:6}  parameter {name}");
        }
    }
}
