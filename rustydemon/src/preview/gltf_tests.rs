use super::gltf::*;
use std::f32::consts::FRAC_1_SQRT_2;

fn json(glb: &[u8]) -> String {
    assert_eq!(&glb[..4], b"glTF");
    assert_eq!(u32::from_le_bytes(glb[4..8].try_into().unwrap()), 2);
    assert_eq!(
        u32::from_le_bytes(glb[8..12].try_into().unwrap()) as usize,
        glb.len()
    );
    let n = u32::from_le_bytes(glb[12..16].try_into().unwrap()) as usize;
    assert_eq!(&glb[16..20], b"JSON");
    assert_eq!(n % 4, 0);
    assert_eq!(&glb[20 + n + 4..20 + n + 8], b"BIN\0");
    String::from_utf8(glb[20..20 + n].to_vec()).unwrap()
}

fn bone(name: &str, parent: Option<usize>, t: [f32; 3]) -> Bone {
    Bone {
        name: name.into(),
        parent,
        rotation: [0.0, 0.0, 0.0, 1.0],
        translation: t,
        scale: [1.0; 3],
    }
}

fn triangle(material: Option<&str>, skin: bool) -> Part {
    Part {
        name: "body".into(),
        material: material.map(str::to_owned),
        positions: vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 0.0, 2.0]],
        uvs: vec![[0.0, 0.0], [1.0, 0.0], [0.0, 1.0]],
        skin: if skin {
            vec![
                [(0, 3.0), (1, 1.0), (0, 0.0), (0, 0.0)],
                [(1, 1.0), (0, 0.0), (0, 0.0), (0, 0.0)],
                [(1, 1.0), (0, 0.0), (0, 0.0), (0, 0.0)],
            ]
        } else {
            vec![]
        },
        indices: vec![0, 1, 2],
        blend: Default::default(),
    }
}

/// [`triangle`], laid over what is behind it as `blend` says.
fn blended(material: &str, blend: super::Blend) -> Part {
    Part {
        blend,
        ..triangle(Some(material), false)
    }
}

/// The model's materials, as the text between the brackets.
fn materials(j: &str) -> &str {
    let from = j.find("\"materials\":[").expect("materials") + 13;
    let len = j[from..].find(']').expect("an end");
    &j[from..from + len]
}

#[test]
fn a_see_through_part_says_so_in_its_material() {
    use super::Blend;
    let written = |blend| {
        let m = Model {
            parts: vec![blended("lash", blend)],
            textures: vec![("lash".into(), vec![0x89, b'P', b'N', b'G'])],
            ..Default::default()
        };
        json(&to_glb(&m))
    };
    for blend in [Blend::Alpha, Blend::AddAlpha] {
        let j = written(blend);
        assert!(
            materials(&j).contains("\"alphaMode\":\"BLEND\""),
            "{blend:?} {j}"
        );
        assert_eq!(materials(&j).matches("\"name\"").count(), 1, "{j}");
        assert!(j.contains("\"material\":0"), "{j}");
    }
    let j = written(Blend::AlphaKey);
    assert!(
        materials(&j).contains("\"alphaMode\":\"MASK\",\"alphaCutoff\":0.5"),
        "{j}"
    );
    // glTF has no word for adding to or multiplying what is behind.
    for blend in [Blend::Opaque, Blend::Add, Blend::Mod, Blend::Mod2x] {
        assert!(!written(blend).contains("alphaMode"), "{blend:?}");
    }
}

#[test]
fn every_material_is_two_sided() {
    use super::Blend;
    // WoW draws cloth, hair and capes from both sides; without this the
    // back of a robe is culled and you see through it from the front.
    for blend in [Blend::Opaque, Blend::Alpha, Blend::AlphaKey, Blend::Add] {
        let m = Model {
            parts: vec![blended("cloth", blend)],
            textures: vec![("cloth".into(), vec![0x89, b'P', b'N', b'G'])],
            ..Default::default()
        };
        let j = json(&to_glb(&m));
        assert!(
            materials(&j).contains("\"doubleSided\":true"),
            "{blend:?} {j}"
        );
    }
}

#[test]
fn a_texture_drawn_two_ways_gets_a_material_for_each() {
    use super::Blend;
    let m = Model {
        parts: vec![
            blended("skin", Blend::Opaque),
            blended("skin", Blend::Alpha),
            blended("hair", Blend::AlphaKey),
            blended("skin", Blend::Alpha),
        ],
        textures: vec![
            ("skin".into(), vec![0x89, b'P', b'N', b'G']),
            ("hair".into(), vec![0x89, b'P', b'N', b'G', 1]),
            ("unused".into(), vec![0x89, b'P', b'N', b'G', 2]),
        ],
        ..Default::default()
    };
    let j = json(&to_glb(&m));
    let all = materials(&j);
    assert_eq!(all.matches("\"name\"").count(), 4, "{all}");
    let at = |name: &str| {
        all.find(&format!("\"name\":\"{name}\""))
            .unwrap_or_else(|| panic!("{name} in {all}"))
    };
    // In the order of the textures, the solid one of each first.  A
    // texture drawn one way keeps its plain name.
    assert!(at("skin") < at("skin_blend") && at("skin_blend") < at("hair"));
    assert!(at("hair") < at("unused"));
    assert!(!all.contains("hair_mask"), "{all}");
    assert_eq!(all.matches("alphaMode").count(), 2, "{all}");
    for (material, parts) in [(0, 1), (1, 2), (2, 1), (3, 0)] {
        let said = format!("\"material\":{material}}}");
        assert_eq!(j.matches(&said).count(), parts, "{said} {j}");
    }
}

#[test]
fn z_up_models_are_turned_y_up() {
    let mut m = Model {
        parts: vec![triangle(None, false)],
        z_up: true,
        ..Default::default()
    };
    assert!(json(&to_glb(&m)).contains("\"max\":[1,2,0]"));
    m.z_up = false;
    assert!(json(&to_glb(&m)).contains("\"max\":[1,0,2]"));
}

#[test]
fn skinned_parts_carry_four_joint_weights_normalised() {
    let m = Model {
        bones: vec![
            bone("Root", None, [0.0; 3]),
            bone("", Some(0), [0.0, 1.0, 0.0]),
        ],
        parts: vec![triangle(None, true)],
        ..Default::default()
    };
    let glb = to_glb(&m);
    let j = json(&glb);
    for want in [
        "\"skins\"",
        "\"inverseBindMatrices\"",
        "\"JOINTS_0\"",
        "\"WEIGHTS_0\"",
        "\"children\":[1]",
    ] {
        assert!(j.contains(want), "{want} missing: {j}");
    }
    // An unnamed bone gets a label from its index.
    assert!(j.contains("\"name\":\"bone_001\""), "{j}");
    // 3:1 becomes 0.75 / 0.25 in the weights buffer.
    let bin = &glb[20 + u32::from_le_bytes(glb[12..16].try_into().unwrap()) as usize + 8..];
    let has = |v: f32| bin.windows(4).any(|w| w == v.to_le_bytes());
    assert!(has(0.75) && has(0.25));
}

/// glTF allows no empty list, so a skeleton with no parts has no list
/// of meshes at all.
#[test]
fn a_model_with_no_parts_lists_no_meshes() {
    let m = Model {
        bones: vec![
            bone("root", None, [0.0; 3]),
            bone("hand", Some(0), [0.0, 0.0, 1.0]),
        ],
        ..Default::default()
    };
    let j = json(&to_glb(&m));
    assert!(!j.contains("\"meshes\""), "{j}");
    assert!(j.contains("\"skins\""), "{j}");
    assert!(!j.contains("[]"), "{j}");
    // With a part, it is listed as before.
    let m = Model {
        parts: vec![triangle(None, false)],
        ..Default::default()
    };
    assert!(json(&to_glb(&m)).contains("\"meshes\":[{"));
}

#[test]
fn textures_attach_by_material_name() {
    let m = Model {
        parts: vec![
            triangle(Some("skin"), false),
            triangle(Some("missing"), false),
        ],
        textures: vec![("skin".into(), vec![0x89, b'P', b'N', b'G'])],
        ..Default::default()
    };
    let j = json(&to_glb(&m));
    assert!(j.contains("\"mimeType\":\"image/png\""));
    assert!(j.contains("\"baseColorTexture\""));
    assert_eq!(j.matches("\"material\":0").count(), 1, "{j}");
}

#[test]
fn animation_channels_target_bones_by_index() {
    let m = Model {
        bones: vec![
            bone("Root", None, [0.0; 3]),
            bone("Arm", Some(0), [1.0, 0.0, 0.0]),
        ],
        animations: vec![Animation {
            name: "wave".into(),
            channels: vec![
                Channel {
                    bone: 1,
                    times: vec![0.0, 0.5],
                    values: Values::Rotation(vec![
                        [0.0, 0.0, 0.0, 1.0],
                        [0.0, 0.0, FRAC_1_SQRT_2, FRAC_1_SQRT_2],
                    ]),
                },
                Channel {
                    bone: 7,
                    times: vec![0.0],
                    values: Values::Scale(vec![[1.0; 3]]),
                },
            ],
        }],
        ..Default::default()
    };
    let j = json(&to_glb(&m));
    assert!(j.contains("\"name\":\"wave\""), "{j}");
    assert!(
        j.contains("\"target\":{\"node\":1,\"path\":\"rotation\"}"),
        "{j}"
    );
    // A channel for a bone the skeleton does not have is dropped.
    assert!(!j.contains("\"path\":\"scale\""), "{j}");
    assert!(j.contains("\"max\":[0.5]"), "{j}");
}

#[test]
fn the_scene_has_one_root_holding_bones_and_parts() {
    let m = Model {
        name: "goblin".into(),
        bones: vec![
            bone("Root", None, [0.0; 3]),
            bone("Bag", None, [1.0, 0.0, 0.0]),
        ],
        parts: vec![triangle(None, true), triangle(None, true)],
        ..Default::default()
    };
    let j = json(&to_glb(&m));
    // Nodes: 2 bones, 2 parts, then the root at index 4.
    assert!(j.contains("\"scenes\":[{\"nodes\":[4]}]"), "{j}");
    assert!(
        j.contains("{\"name\":\"goblin\",\"children\":[0,1,2,3]}"),
        "{j}"
    );
}

#[test]
fn identical_textures_are_stored_once() {
    let png = vec![0x89, b'P', b'N', b'G', 1, 2, 3];
    let m = Model {
        parts: vec![triangle(Some("a"), false), triangle(Some("b"), false)],
        textures: vec![("a".into(), png.clone()), ("b".into(), png)],
        ..Default::default()
    };
    let j = json(&to_glb(&m));
    assert_eq!(j.matches("\"mimeType\"").count(), 1, "{j}");
    // Two materials, one texture between them.
    assert_eq!(
        j.matches("\"baseColorTexture\":{\"index\":0}").count(),
        2,
        "{j}"
    );
}

fn bin(glb: &[u8]) -> &[u8] {
    let n = u32::from_le_bytes(glb[12..16].try_into().unwrap()) as usize;
    &glb[20 + n + 8..]
}

/// Whether the numbers appear in a row; minus zero counts as zero.
fn holds(haystack: &[u8], floats: &[f32]) -> bool {
    let all: Vec<f32> = haystack
        .as_chunks::<4>()
        .0
        .iter()
        .map(|b| f32::from_le_bytes(*b))
        .collect();
    all.windows(floats.len()).any(|w| w == floats)
}

#[test]
fn bind_matrices_given_with_the_model_are_written_as_they_are() {
    // The bone rests at x = 1, yet the model says its bind pose is x = 5.
    let mut m = Model {
        bones: vec![bone("Root", None, [1.0, 0.0, 0.0])],
        parts: vec![triangle(None, true)],
        ..Default::default()
    };
    m.parts[0].skin = vec![[(0, 1.0), (0, 0.0), (0, 0.0), (0, 0.0)]; 3];
    let from_rest = [
        1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, -1.0, 0.0, 0.0, 1.0,
    ];
    assert!(holds(bin(&to_glb(&m)), &from_rest));

    m.inverse_bind = vec![[
        [1.0, 0.0, 0.0, -5.0],
        [0.0, 1.0, 0.0, -6.0],
        [0.0, 0.0, 1.0, -7.0],
        [0.0, 0.0, 0.0, 1.0],
    ]];
    let given = [
        1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, -5.0, -6.0, -7.0, 1.0,
    ];
    let glb = to_glb(&m);
    assert!(holds(bin(&glb), &given));
    assert!(!holds(bin(&glb), &from_rest));

    // Turned Y-up with the rest of a Z-up model.
    m.z_up = true;
    let turned = [
        1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, -5.0, -7.0, 6.0, 1.0,
    ];
    assert!(holds(bin(&to_glb(&m)), &turned));
}

#[test]
fn bind_matrices_that_do_not_match_the_bones_are_ignored() {
    let mut m = Model {
        bones: vec![bone("Root", None, [1.0, 0.0, 0.0])],
        parts: vec![triangle(None, true)],
        inverse_bind: vec![[[9.0; 4]; 4]; 2],
        ..Default::default()
    };
    m.parts[0].skin = vec![[(0, 1.0), (0, 0.0), (0, 0.0), (0, 0.0)]; 3];
    assert!(!holds(bin(&to_glb(&m)), &[9.0; 16]));
}

#[test]
fn a_glow_names_its_blend_for_a_viewer_that_can_add() {
    use super::Blend;
    // glTF cannot say "add this to what is behind", so the material
    // carries the word in its extras for a viewer that can.
    let written = |blend| {
        let m = Model {
            parts: vec![blended("orb", blend)],
            textures: vec![("orb".into(), vec![0x89, b'P', b'N', b'G'])],
            ..Default::default()
        };
        json(&to_glb(&m))
    };
    for (blend, word) in [
        (Blend::Add, "add"),
        (Blend::AddAlpha, "add_alpha"),
        (Blend::Mod, "mod"),
        (Blend::Mod2x, "mod2x"),
    ] {
        let j = written(blend);
        let said = format!("\"extras\":{{\"blend\":\"{word}\"}}");
        assert!(materials(&j).contains(&said), "{blend:?} {j}");
    }
    for blend in [Blend::Opaque, Blend::AlphaKey, Blend::Alpha] {
        assert!(!written(blend).contains("extras"), "{blend:?}");
    }
}

#[test]
fn a_texture_drawn_solid_and_as_a_glow_gets_a_material_for_each() {
    use super::Blend;
    let m = Model {
        parts: vec![
            blended("eye", Blend::Add),
            blended("eye", Blend::Opaque),
            blended("eye", Blend::Mod),
        ],
        textures: vec![("eye".into(), vec![0x89, b'P', b'N', b'G'])],
        ..Default::default()
    };
    let j = json(&to_glb(&m));
    let all = materials(&j);
    assert_eq!(all.matches("\"name\"").count(), 3, "{all}");
    let at = |name: &str| {
        all.find(&format!("\"name\":\"{name}\""))
            .unwrap_or_else(|| panic!("{name} in {all}"))
    };
    // The solid one first and plainly named.
    assert!(at("eye") < at("eye_add") && at("eye_add") < at("eye_mod"));
    assert_eq!(all.matches("extras").count(), 2, "{all}");
    // Each part points at its own: the glow at 1, the solid at 0.
    let first = j.find("\"material\":").expect("a material");
    assert!(j[first..].starts_with("\"material\":1"), "{j}");
}
