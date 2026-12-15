#![allow(clippy::indexing_slicing, clippy::arithmetic_side_effects)]

use super::*;

fn u(v: u32) -> Vec<u8> {
    v.to_le_bytes().to_vec()
}

fn f(v: &[f32]) -> Vec<u8> {
    v.iter().flat_map(|x| x.to_le_bytes()).collect()
}

fn chunk(tag: &[u8; 4], body: &[u8]) -> Vec<u8> {
    [&tag[..], &u(body.len() as u32), body].concat()
}

/// A block that starts with its own size, which counts itself.
fn sized(body: &[u8]) -> Vec<u8> {
    [&u(body.len() as u32 + 4)[..], body].concat()
}

fn counted(tag: &[u8; 4], count: usize, body: &[u8]) -> Vec<u8> {
    [&tag[..], &u(count as u32), body].concat()
}

fn text(s: &str, len: usize) -> Vec<u8> {
    let mut v = s.as_bytes().to_vec();
    v.resize(len, 0);
    v
}

fn mdx(version: u32, chunks: &[Vec<u8>]) -> Vec<u8> {
    [
        b"MDLX".to_vec(),
        chunk(b"VERS", &u(version)),
        chunks.concat(),
    ]
    .concat()
}

fn seq(name: &str, start: u32, end: u32) -> Vec<u8> {
    [text(name, 80), u(start), u(end), vec![0; 44]].concat()
}

fn tex(replaceable: u32, path: &str) -> Vec<u8> {
    [u(replaceable), text(path, 260), u(0)].concat()
}

fn track(tag: &[u8; 4], kind: u32, global: u32, keys: &[(u32, u32)]) -> Vec<u8> {
    let mut v = [&tag[..], &u(keys.len() as u32), &u(kind), &u(global)].concat();
    for (time, value) in keys {
        v.extend([u(*time), u(*value)].concat());
        if kind > 1 {
            v.extend([0u8; 8]);
        }
    }
    v
}

/// A layer as version 1100 and later store it.
fn layer(filter: u32, textures: &[u32], tracks: &[u8]) -> Vec<u8> {
    let mut v = [u(filter), u(0), u(0), u(u32::MAX), u(0)].concat();
    v.extend(f(&[1.0, 1.0, 1.0, 1.0, 1.0, 0.0, 0.0]));
    v.extend([u(u32::from(textures.len() > 1)), u(textures.len() as u32)].concat());
    for (slot, t) in textures.iter().enumerate() {
        v.extend([u(*t), u(slot as u32)].concat());
    }
    v.extend(tracks);
    sized(&v)
}

fn material(layers: &[Vec<u8>]) -> Vec<u8> {
    sized(&[u(0), u(0), counted(b"LAYS", layers.len(), &layers.concat())].concat())
}

const CORNERS: [f32; 9] = [0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0];

struct Geo {
    faces: Vec<u16>,
    kind: u32,
    material: u32,
    lod: u32,
    /// Bytes per skin value; 0 for no skin data.
    skin: usize,
    lod_fields: bool,
}

impl Default for Geo {
    fn default() -> Self {
        Geo {
            faces: vec![0, 1, 2],
            kind: 4,
            material: 0,
            lod: 0,
            skin: 0,
            lod_fields: true,
        }
    }
}

fn geoset(g: &Geo) -> Vec<u8> {
    let faces: Vec<u8> = g.faces.iter().flat_map(|i| i.to_le_bytes()).collect();
    let mut v = [
        counted(b"VRTX", 3, &f(&CORNERS)),
        counted(b"NRMS", 3, &f(&CORNERS)),
        counted(b"PTYP", 1, &u(g.kind)),
        counted(b"PCNT", 1, &u(g.faces.len() as u32)),
        counted(b"PVTX", g.faces.len(), &faces),
        counted(b"GNDX", 3, &[0, 0, 0]),
        counted(b"MTGC", 1, &u(1)),
        counted(b"MATS", 1, &u(0)),
        u(g.material),
        u(0),
        u(0),
    ]
    .concat();
    if g.lod_fields {
        v.extend([u(g.lod), text("part", 80)].concat());
    }
    v.extend([f(&[0.0; 7]), u(1), f(&[0.0; 7])].concat());
    if g.skin > 0 {
        v.extend(counted(b"TANG", 3, &[0; 48]));
        v.extend(counted(b"SKIN", 24, &vec![7; 24 * g.skin]));
    }
    v.extend(counted(
        b"UVAS",
        1,
        &counted(b"UVBS", 3, &f(&[0.0, 0.5, 1.0, 0.0, 0.25, 1.0])),
    ));
    sized(&v)
}

fn one(geo: Geo) -> Vec<u8> {
    mdx(1800, &[chunk(b"GEOS", &geoset(&geo))])
}

fn geoa(geoset: u32, alpha: f32, tracks: &[u8]) -> Vec<u8> {
    sized(&[f(&[alpha]), u(0), f(&[1.0; 3]), u(geoset), tracks.to_vec()].concat())
}

#[test]
fn reads_a_model() {
    let data = mdx(
        1800,
        &[
            chunk(b"MODL", &[text("footman", 80), vec![0; 292]].concat()),
            chunk(
                b"SEQS",
                &[seq("Stand 1", 0, 1500), seq("Death", 1533, 2000)].concat(),
            ),
            chunk(
                b"MTLS",
                &material(&[layer(0, &[1], &[]), layer(2, &[0], &[])]),
            ),
            chunk(
                b"TEXS",
                &[tex(0, "Textures\\Footman.blp"), tex(1, "")].concat(),
            ),
            chunk(b"ODD ", &[1, 2, 3]),
            chunk(b"GEOS", &geoset(&Geo::default())),
        ],
    );
    let m = parse(&data).unwrap();
    assert_eq!((m.version, m.name.as_str()), (1800, "footman"));
    assert_eq!(
        m.sequences[1],
        Sequence {
            name: "Death".into(),
            start: 1533,
            end: 2000
        }
    );
    assert_eq!(m.textures[0].path, "Textures\\Footman.blp");
    assert_eq!(m.textures[1].replaceable, 1);
    let layers = &m.materials[0].layers;
    assert_eq!(
        (layers[0].filter, layers[0].texture),
        (Filter::Opaque, Some(1))
    );
    assert_eq!(
        (layers[1].filter, layers[1].texture),
        (Filter::Blend, Some(0))
    );
    let g = &m.geosets[0];
    assert_eq!(g.positions, [[0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]]);
    assert_eq!(g.uvs, [[0.0, 0.5], [1.0, 0.0], [0.25, 1.0]]);
    assert_eq!(
        (g.indices.as_slice(), g.name.as_str(), g.visible),
        (&[0, 1, 2][..], "part", true)
    );
}

#[test]
fn reads_skinned_parts_with_one_or_two_bytes_per_value() {
    for skin in [1, 2] {
        let m = parse(&one(Geo {
            skin,
            ..Default::default()
        }))
        .unwrap();
        assert_eq!(m.geosets[0].uvs[1], [1.0, 0.0], "{skin} bytes");
    }
}

#[test]
fn reads_the_layers_and_parts_of_older_versions() {
    for (version, extra) in [(800, 0), (900, 4), (1000, 24)] {
        let layer = sized(
            &[
                u(3),
                u(0),
                u(5),
                u(u32::MAX),
                u(0),
                f(&[0.5]),
                vec![0; extra],
            ]
            .concat(),
        );
        let shader = if version >= 900 {
            text("Shader_HD", 80)
        } else {
            vec![]
        };
        let m = sized(&[u(0), u(0), shader, counted(b"LAYS", 1, &layer)].concat());
        let geo = Geo {
            lod_fields: version >= 900,
            ..Default::default()
        };
        let data = mdx(
            version,
            &[chunk(b"MTLS", &m), chunk(b"GEOS", &geoset(&geo))],
        );
        let m = parse(&data).unwrap();
        let expected = Layer {
            filter: Filter::Additive,
            texture: Some(5),
            orm: None,
            alpha: 0.5,
        };
        assert_eq!(m.materials[0].layers, [expected], "version {version}");
        assert_eq!(m.geosets[0].uvs.len(), 3, "version {version}");
    }
}

#[test]
fn finds_the_team_colour_map_of_a_reforged_layer() {
    let data = mdx(
        1800,
        &[chunk(
            b"MTLS",
            &material(&[layer(1, &[7, 8, 9, 10, 11, 12], &[])]),
        )],
    );
    let l = &parse(&data).unwrap().materials[0].layers[0];
    assert_eq!(
        (l.filter, l.texture, l.orm),
        (Filter::Transparent, Some(7), Some(9))
    );
}

#[test]
fn hides_what_is_hidden_while_the_model_stands() {
    let on = 1f32.to_bits();
    let data = mdx(
        1800,
        &[
            chunk(
                b"SEQS",
                &[seq("Death", 0, 900), seq("Stand", 1000, 2000)].concat(),
            ),
            chunk(b"GEOS", &geoset(&Geo::default()).repeat(4)),
            chunk(
                b"GEOA",
                &[
                    // Shown in the death only.
                    geoa(0, 1.0, &track(b"KGAO", 0, u32::MAX, &[(0, on), (1000, 0)])),
                    // Keyed in the death only, so it keeps its default.
                    geoa(1, 1.0, &track(b"KGAO", 0, u32::MAX, &[(0, 0)])),
                    // Always off.
                    geoa(2, 0.0, &[]),
                ]
                .concat(),
            ),
        ],
    );
    let m = parse(&data).unwrap();
    let visible: Vec<bool> = m.geosets.iter().map(|g| g.visible).collect();
    assert_eq!(visible, [false, true, false, true]);
    assert_eq!(m.idle().count(), 2);
}

#[test]
fn hides_parts_whose_material_is_faded_out() {
    let gone = track(b"KMTA", 1, u32::MAX, &[(0, 0)]);
    let data = mdx(
        1800,
        &[
            chunk(b"SEQS", &seq("Stand", 0, 900)),
            chunk(
                b"MTLS",
                &[
                    material(&[layer(0, &[0], &gone)]),
                    material(&[layer(0, &[0], &[])]),
                ]
                .concat(),
            ),
            chunk(
                b"GEOS",
                &[
                    geoset(&Geo::default()),
                    geoset(&Geo {
                        material: 1,
                        ..Default::default()
                    }),
                ]
                .concat(),
            ),
        ],
    );
    let m = parse(&data).unwrap();
    assert_eq!(m.idle().map(|g| g.material).collect::<Vec<_>>(), [1]);
}

#[test]
fn draws_only_the_most_detailed_parts() {
    let geos: Vec<u8> = [0, 1, 2, 0]
        .iter()
        .flat_map(|&lod| {
            geoset(&Geo {
                lod,
                ..Default::default()
            })
        })
        .collect();
    let m = parse(&mdx(1800, &[chunk(b"GEOS", &geos)])).unwrap();
    assert_eq!((m.geosets.len(), m.idle().count()), (4, 2));
}

#[test]
fn a_texture_that_changes_over_time_uses_its_idle_one() {
    let flip = track(b"KMTF", 0, u32::MAX, &[(0, 3), (1000, 4)]);
    let data = mdx(
        1800,
        &[
            chunk(b"MTLS", &material(&[layer(0, &[0], &flip)])),
            chunk(b"SEQS", &seq("Stand", 1000, 2000)),
        ],
    );
    assert_eq!(
        parse(&data).unwrap().materials[0].layers[0].texture,
        Some(4)
    );
}

#[test]
fn refuses_what_is_not_a_model() {
    for bad in [&b""[..], b"MDL", b"MD20aaaaaaaa"] {
        assert_eq!(parse(bad), Err(MdxError::NotMdx));
    }
    assert!(parse(b"MDLX").unwrap().geosets.is_empty());
}

#[test]
fn refuses_faces_it_cannot_draw() {
    assert!(parse(&one(Geo {
        faces: vec![0, 1, 3],
        ..Default::default()
    }))
    .is_err());
    assert!(parse(&one(Geo {
        faces: vec![0, 1],
        ..Default::default()
    }))
    .is_err());
    assert!(parse(&one(Geo {
        kind: 5,
        ..Default::default()
    }))
    .is_err());
}

#[test]
fn refuses_too_many_layers() {
    let layers = vec![layer(0, &[0], &[]); MAX_LAYERS + 1];
    assert!(parse(&mdx(1800, &[chunk(b"MTLS", &material(&layers))])).is_err());
}

#[test]
fn positions_that_are_not_numbers_become_zero() {
    let mut data = one(Geo::default());
    let at = data.windows(4).position(|w| w == b"VRTX").unwrap() + 8;
    data[at..at + 4].copy_from_slice(&f32::NAN.to_le_bytes());
    data[at + 4..at + 8].copy_from_slice(&f32::INFINITY.to_le_bytes());
    assert_eq!(parse(&data).unwrap().geosets[0].positions[0], [0.0; 3]);
}

fn full() -> Vec<u8> {
    let fade = track(b"KMTA", 3, u32::MAX, &[(0, 1), (5, 2)]);
    mdx(
        1800,
        &[
            chunk(b"MODL", &[text("m", 80), vec![0; 292]].concat()),
            chunk(b"SEQS", &seq("Stand", 0, 100)),
            chunk(b"MTLS", &material(&[layer(1, &[0, 1, 2, 0, 0, 0], &fade)])),
            chunk(
                b"TEXS",
                &[tex(0, "a.tif"), tex(1, ""), tex(0, "b.tif")].concat(),
            ),
            chunk(
                b"GEOS",
                &geoset(&Geo {
                    skin: 2,
                    ..Default::default()
                }),
            ),
            chunk(b"GEOA", &geoa(0, 1.0, &track(b"KGAO", 1, 0, &[(0, 1)]))),
        ],
    )
}

#[test]
fn refuses_a_file_cut_short() {
    let data = full();
    assert_eq!(parse(&data).unwrap().geosets.len(), 1);
    // A cut between two chunks leaves a shorter, whole file.
    let mut between = vec![4];
    while let Some(len) = data
        .get(between[between.len() - 1] + 4..)
        .and_then(|d| d.first_chunk())
    {
        between.push(between[between.len() - 1] + 8 + u32::from_le_bytes(*len) as usize);
    }
    for end in 4..=data.len() {
        assert_eq!(
            parse(&data[..end]).is_ok(),
            between.contains(&end),
            "cut at {end}"
        );
    }
}

#[test]
fn survives_wrong_numbers_anywhere() {
    let data = full();
    for at in 0..data.len() - 3 {
        for bad in [0, 1, 3, 5, 0x7FFF_FFFF, 0x8000_0000, 0xFFFF_FFF0, u32::MAX] {
            let mut data = data.clone();
            data[at..at + 4].copy_from_slice(&u(bad));
            if let Ok(m) = parse(&data) {
                for g in &m.geosets {
                    assert_eq!(g.uvs.len(), g.positions.len());
                    assert!(g.indices.iter().all(|&i| (i as usize) < g.positions.len()));
                }
            }
        }
    }
}

#[test]
fn shows_every_part_when_all_are_hidden_at_rest() {
    let geos: Vec<u8> = [0, 1]
        .iter()
        .flat_map(|&lod| {
            geoset(&Geo {
                lod,
                ..Default::default()
            })
        })
        .collect();
    let off = [geoa(0, 0.0, &[]), geoa(1, 0.0, &[])].concat();
    let m = parse(&mdx(1800, &[chunk(b"GEOS", &geos), chunk(b"GEOA", &off)])).unwrap();
    assert_eq!(m.idle().map(|g| g.lod).collect::<Vec<_>>(), [0]);
}
