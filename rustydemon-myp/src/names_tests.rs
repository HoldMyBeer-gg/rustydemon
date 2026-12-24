use super::*;

const CHEST: &str = r#"<Assets>
  <Asset>
    <ID>1000065</ID>
    <ArtName>chest_armor01_heavy_bh_a02</ArtName>
    <BaseFile>/art/dynamic/chest/model/chest_armor01_[bt]_archetype.gr2</BaseFile>
    <Attachments>
      <Attachment id="1001334" name="shoulder" filename="/art/dynamic/chest/model/chest_armor01_[bt]_shld.gr2" />
    </Attachments>
    <Materials>
      <Material id="1001117" name="bh a02c01 u" filename="/art/shaders/materials/Chest_Armor01_c01_u.mat">
        <MaterialOverrides>
          <MaterialOverride index="-1" filename="/art/shaders/materials/eye_c01.mat" />
        </MaterialOverrides>
      </Material>
      <Material id="1002112" name="c04" filename="/art/shaders/materials/chest_armor01_c04_[gen].mat" />
    </Materials>
    <Bodytypes>
      <Bodytype>bfn</Bodytype>
      <Bodytype>bmn</Bodytype>
    </Bodytypes>
  </Asset>
  <Asset>
    <BaseFile>/art/dynamic/chest/model/chest_wookiee_[bt].gr2</BaseFile>
    <Bodytypes>
      <Bodytype>bma</Bodytype>
    </Bodytypes>
  </Asset>
</Assets>"#;

fn sorted(mut paths: Vec<String>) -> Vec<String> {
    paths.sort();
    paths
}

// ── Manifests ───────────────────────────────────────────────────────────────

#[test]
fn a_manifest_names_models_attachments_and_materials() {
    let paths = manifest_paths(CHEST.as_bytes());
    for want in [
        "/resources/art/dynamic/chest/model/chest_armor01_bfn_archetype.gr2",
        "/resources/art/dynamic/chest/model/chest_armor01_bmn_archetype.gr2",
        "/resources/art/dynamic/chest/model/chest_armor01_bfn_shld.gr2",
        "/resources/art/dynamic/chest/model/chest_armor01_bmn_shld.gr2",
        "/resources/art/shaders/materials/eye_c01.mat",
    ] {
        assert!(paths.contains(&want.to_owned()), "{want} not in {paths:?}");
    }
}

#[test]
fn names_come_out_in_lower_case() {
    let paths = manifest_paths(CHEST.as_bytes());
    assert!(paths.contains(&"/resources/art/shaders/materials/chest_armor01_c01_u.mat".to_owned()));
    assert!(paths.iter().all(|p| *p == p.to_lowercase()), "{paths:?}");
}

/// `[gen]` stands for the sex a material is cut for: female, male, or both.
#[test]
fn a_material_for_either_sex_is_named_for_each() {
    let paths = manifest_paths(CHEST.as_bytes());
    for gen in ["f", "m", "u"] {
        let want = format!("/resources/art/shaders/materials/chest_armor01_c04_{gen}.mat");
        assert!(paths.contains(&want), "{want} not in {paths:?}");
    }
}

#[test]
fn an_assets_body_types_are_its_own() {
    let paths = manifest_paths(CHEST.as_bytes());
    let wookiee: Vec<&String> = paths.iter().filter(|p| p.contains("wookiee")).collect();
    assert_eq!(
        wookiee,
        ["/resources/art/dynamic/chest/model/chest_wookiee_bma.gr2"]
    );
    assert!(
        !paths.iter().any(|p| p.contains("armor01_bma")),
        "{paths:?}"
    );
}

#[test]
fn no_placeholder_is_left_in_a_name() {
    let text = "<Asset><BaseFile>/art/a_[bt].gr2</BaseFile>\
                <BaseFile>/art/b_[zz].gr2</BaseFile>\
                <BaseFile>/art/c_[gen.gr2</BaseFile></Asset>";
    assert_eq!(manifest_paths(text.as_bytes()), Vec::<String>::new());
}

#[test]
fn a_manifest_with_a_byte_order_mark_reads() {
    let mut text = vec![0xEF, 0xBB, 0xBF];
    text.extend_from_slice(b"<Assets><Asset><BaseFile>/art/a.gr2</BaseFile></Asset></Assets>");
    assert_eq!(manifest_paths(&text), ["/resources/art/a.gr2"]);
}

// ── Materials ───────────────────────────────────────────────────────────────

const GARMENT: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<Material>
  <Derived>Garment</Derived>
  <input>
    <semantic>DiffuseMap</semantic>
    <type>texture</type>
    <value>art\dynamic\outfit\Texture\___psd\chest_a02c01_u_d</value>
  </input>
  <input>
    <semantic>PaletteMap</semantic>
    <type>texture</type>
    <value>/art/dynamic/outfit/texture/chest_a02c01_u_h.dds</value>
  </input>
  <input>
    <semantic>palette1</semantic>
    <type>vector4</type>
    <value>0,0.5,0,1</value>
  </input>
  <input>
    <semantic>Empty</semantic>
    <type>texture</type>
    <value />
  </input>
  <input>
    <semantic>FlagValue</semantic>
    <type>bool</type>
    <value>False</value>
  </input>
</Material>"#;

/// A material names a texture with backslashes and no extension.
#[test]
fn a_material_names_its_textures() {
    assert_eq!(
        sorted(material_paths(GARMENT.as_bytes())),
        [
            "/resources/art/dynamic/outfit/texture/___psd/chest_a02c01_u_d.dds",
            "/resources/art/dynamic/outfit/texture/chest_a02c01_u_h.dds",
        ]
    );
}

// ── Whatever a file says ────────────────────────────────────────────────────

#[test]
fn nothing_is_named_by_nothing() {
    assert!(manifest_paths(b"").is_empty());
    assert!(material_paths(b"").is_empty());
    assert!(manifest_paths(b"<Assets></Assets>").is_empty());
    assert!(material_paths(b"<Material></Material>").is_empty());
}

#[test]
fn bytes_that_are_not_text_name_nothing() {
    let noise: Vec<u8> = (0..4096u32)
        .map(|i| (i.wrapping_mul(2_654_435_761) >> 24) as u8)
        .collect();
    let _ = manifest_paths(&noise);
    let _ = material_paths(&noise);
    assert!(manifest_paths(&[0xFF; 64]).is_empty());
    assert!(material_paths(&[0xFF; 64]).is_empty());
}

#[test]
fn a_tag_cut_short_names_nothing() {
    for cut in [
        "<Asset><BaseFile>/art/a.gr2",
        "<Asset><BaseFile>",
        "<Asset><Material filename=\"/art/a.mat",
        "<Asset><Material filename=",
        "<Asset><Bodytypes><Bodytype>bfn",
        "<Asset",
    ] {
        assert!(manifest_paths(cut.as_bytes()).is_empty(), "{cut}");
    }
    assert!(material_paths(b"<input><value>art\\a\\b_d").is_empty());
}

#[test]
fn a_name_that_climbs_out_is_not_passed_on() {
    for bad in [
        "/art/../../../etc/passwd.gr2",
        "../../etc/passwd",
        "/art/./a.gr2",
        "C:\\windows\\system32\\a.gr2",
        "/art//a.gr2",
        "//server/share/a.gr2",
        "/art/a\u{0}b.gr2",
        "/art/a\nb.gr2",
        "",
        "/",
    ] {
        let manifest = format!("<Asset><BaseFile>{bad}</BaseFile></Asset>");
        assert!(manifest_paths(manifest.as_bytes()).is_empty(), "{bad:?}");
        let material = format!("<input><value>{bad}</value></input>");
        assert!(material_paths(material.as_bytes()).is_empty(), "{bad:?}");
    }
}

#[test]
fn a_name_longer_than_any_path_is_not_passed_on() {
    let long = format!("/art/{}.gr2", "a".repeat(MAX_NAME_LEN));
    let manifest = format!("<Asset><BaseFile>{long}</BaseFile></Asset>");
    assert!(manifest_paths(manifest.as_bytes()).is_empty());
}

#[test]
fn a_body_type_that_is_not_a_plain_word_is_not_used() {
    for bad in ["../x", "b f", "", "a/b", &"b".repeat(200)] {
        let text = format!(
            "<Asset><BaseFile>/art/a_[bt].gr2</BaseFile><Bodytype>{bad}</Bodytype></Asset>"
        );
        assert!(manifest_paths(text.as_bytes()).is_empty(), "{bad:?}");
    }
}

/// Each body type multiplies an asset's names, so both are bounded.
#[test]
fn a_file_cannot_ask_for_names_without_end() {
    let mut text = String::from("<Asset>");
    for i in 0..2_000 {
        text.push_str(&format!("<Bodytype>b{i}</Bodytype>"));
    }
    for i in 0..2_000 {
        text.push_str(&format!("<BaseFile>/art/a{i}_[bt]_[gen].gr2</BaseFile>"));
    }
    text.push_str("</Asset>");
    let paths = manifest_paths_capped(text.as_bytes(), 5_000);
    assert_eq!(paths.len(), 5_000);

    let many: String = (0..10_000)
        .map(|i| format!("<input><value>art\\t\\x{i}_d</value></input>"))
        .collect();
    assert_eq!(material_paths_capped(many.as_bytes(), 100).len(), 100);
}

#[test]
fn a_long_run_of_openings_is_read_once_through() {
    // Quadratic work here would take minutes.
    let text = "<Asset><BaseFile>".repeat(200_000);
    assert!(manifest_paths(text.as_bytes()).is_empty());
    let text = "<value>".repeat(400_000);
    assert!(material_paths(text.as_bytes()).is_empty());
}

// ── An install's names ──────────────────────────────────────────────────────

#[test]
fn an_install_names_what_its_manifests_and_materials_name() {
    use crate::fixture::{install, MANIFEST_PATH, MATERIAL_PATH, NAMED_PATH, TEXTURE_PATH};
    let inst = install("names");
    let known = crate::Install::open(&inst.root).unwrap().known_paths();
    for want in [MANIFEST_PATH, NAMED_PATH, MATERIAL_PATH, TEXTURE_PATH] {
        assert!(known.contains(&want.to_owned()), "{want} not in {known:?}");
    }
    let mut once = known.clone();
    once.dedup();
    assert_eq!(once, known, "sorted, each name once");
}

#[test]
fn an_install_without_manifests_names_nothing() {
    let dir = std::env::temp_dir().join(format!("rd-myp-nonames-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("Assets")).unwrap();
    std::fs::write(dir.join("Assets/a.tor"), crate::fixture::three_files()).unwrap();
    let known = crate::Install::open(&dir).unwrap().known_paths();
    let _ = std::fs::remove_dir_all(&dir);
    assert!(known.is_empty(), "{known:?}");
}

#[test]
fn a_manifest_slot_has_one_path() {
    assert_eq!(
        manifest_path("boot"),
        "/resources/art/dynamic/boot/index.xml"
    );
}

#[test]
#[ignore = "needs an install: set SWTOR_ASSETS"]
fn a_real_install_names_thousands_of_files() {
    let assets = std::env::var("SWTOR_ASSETS").unwrap();
    let root = std::path::Path::new(&assets).parent().unwrap();
    let install = crate::Install::open(root).unwrap();
    let started = std::time::Instant::now();
    let known = install.known_paths();
    let held = known
        .iter()
        .filter(|p| install.find(crate::hash_path(p)).is_some())
        .count();
    println!(
        "{} names in {:?}, {held} of them held by the install",
        known.len(),
        started.elapsed()
    );
    assert!(held > 10_000, "{held}");
}

// ── One input of a material ─────────────────────────────────────────────────

#[test]
fn a_material_gives_the_texture_of_one_input() {
    assert_eq!(
        material_texture(GARMENT.as_bytes(), "DiffuseMap").as_deref(),
        Some("/resources/art/dynamic/outfit/texture/___psd/chest_a02c01_u_d.dds")
    );
    assert_eq!(
        material_texture(GARMENT.as_bytes(), "palettemap").as_deref(),
        Some("/resources/art/dynamic/outfit/texture/chest_a02c01_u_h.dds")
    );
}

#[test]
fn an_input_that_is_not_a_texture_or_not_there_gives_none() {
    for semantic in ["palette1", "Empty", "FlagValue", "GlossMap", ""] {
        assert_eq!(
            material_texture(GARMENT.as_bytes(), semantic),
            None,
            "{semantic}"
        );
    }
    assert_eq!(material_texture(b"", "DiffuseMap"), None);
    assert_eq!(material_texture(&[0xFF; 64], "DiffuseMap"), None);
}

#[test]
fn an_input_cut_short_or_climbing_out_gives_none() {
    for bad in [
        "<input><semantic>DiffuseMap</semantic><value>art\\a\\b_d",
        "<input><semantic>DiffuseMap</semantic>",
        "<input><semantic>DiffuseMap",
        "<input><semantic>DiffuseMap</semantic><value>..\\..\\secret</value></input>",
        "<input><semantic>DiffuseMap</semantic><value>C:\\secret\\a</value></input>",
        "<input><value>art\\a\\b_d</value></input>",
    ] {
        assert_eq!(
            material_texture(bad.as_bytes(), "DiffuseMap"),
            None,
            "{bad}"
        );
    }
}

#[test]
fn the_first_input_of_a_name_is_the_one_used() {
    let text = "<input><semantic>DiffuseMap</semantic><value>art\\a\\one</value></input>\
                <input><semantic>DiffuseMap</semantic><value>art\\a\\two</value></input>";
    assert_eq!(
        material_texture(text.as_bytes(), "DiffuseMap").as_deref(),
        Some("/resources/art/a/one.dds")
    );
}

#[test]
fn a_material_is_kept_with_the_shaders() {
    assert_eq!(
        material_path("Hair_Crab_A01").as_deref(),
        Some("/resources/art/shaders/materials/hair_crab_a01.mat")
    );
    for bad in ["", "../../x", "a/b", "a\\b", "C:x", &"m".repeat(600)] {
        assert_eq!(material_path(bad), None, "{bad:?}");
    }
}

// ── What a model wears ──────────────────────────────────────────────────────

const ARMOR: &str = "/resources/art/dynamic/chest/model/chest_armor01_bfn_archetype.gr2";

#[test]
fn a_manifest_gives_the_materials_of_the_asset_a_model_belongs_to() {
    assert_eq!(
        manifest_materials(CHEST.as_bytes(), ARMOR),
        [
            "/resources/art/shaders/materials/chest_armor01_c01_u.mat",
            "/resources/art/shaders/materials/chest_armor01_c04_f.mat",
            "/resources/art/shaders/materials/chest_armor01_c04_m.mat",
            "/resources/art/shaders/materials/chest_armor01_c04_u.mat",
        ],
        "its materials in order, without the overrides inside them"
    );
}

#[test]
fn an_attachment_wears_what_its_asset_wears() {
    let shoulder = "/resources/art/dynamic/chest/model/chest_armor01_bmn_shld.gr2";
    assert_eq!(manifest_materials(CHEST.as_bytes(), shoulder).len(), 4);
}

#[test]
fn a_model_is_found_however_its_path_is_spelled() {
    for spelled in [
        "resources/art/dynamic/chest/model/chest_armor01_bfn_archetype.gr2",
        "/art/dynamic/chest/model/chest_armor01_bfn_archetype.gr2",
        "/RESOURCES/ART/Dynamic/Chest/Model/Chest_Armor01_BFN_Archetype.GR2",
        "resources\\art\\dynamic\\chest\\model\\chest_armor01_bfn_archetype.gr2",
    ] {
        assert_eq!(
            manifest_materials(CHEST.as_bytes(), spelled).len(),
            4,
            "{spelled}"
        );
    }
}

#[test]
fn a_model_no_asset_names_wears_nothing() {
    for model in [
        "/resources/art/dynamic/chest/model/chest_armor01_bma_archetype.gr2",
        "/resources/art/dynamic/chest/model/other.gr2",
        "swtor_main_art_dynamic_chest_1/0123456789abcdef",
        "../../etc/passwd",
        "",
    ] {
        assert!(
            manifest_materials(CHEST.as_bytes(), model).is_empty(),
            "{model:?}"
        );
    }
    assert!(manifest_materials(b"", ARMOR).is_empty());
    assert!(manifest_materials(&[0xFF; 64], ARMOR).is_empty());
    assert!(
        manifest_materials(b"<Asset><BaseFile>/art/dynamic/chest/model/chest_", ARMOR).is_empty()
    );
}

#[test]
fn an_asset_cannot_name_materials_without_end() {
    let mut text = String::from("<Asset><BaseFile>/art/a.gr2</BaseFile>");
    for i in 0..5_000 {
        text.push_str(&format!(
            "<Material id=\"{i}\" filename=\"/art/m{i}_[gen].mat\" />"
        ));
    }
    let found = manifest_materials(text.as_bytes(), "/resources/art/a.gr2");
    assert_eq!(found.len(), MAX_MATERIALS_PER_ASSET);

    let mut text = String::from("<Asset>");
    for i in 0..50_000 {
        text.push_str(&format!(
            "<BaseFile>/art/b{i}_[bt].gr2</BaseFile><Bodytype>t{i}</Bodytype>"
        ));
    }
    text.push_str("<Material filename=\"/art/m.mat\" /></Asset>");
    let _ = manifest_materials(text.as_bytes(), "/resources/art/zz.gr2");
}

#[test]
fn the_kind_of_art_is_read_off_a_models_path() {
    assert_eq!(
        slot_of("resources/art/dynamic/hair/model/hair_bfn_lana_a01.gr2"),
        Some("hair")
    );
    assert_eq!(
        slot_of("/Resources/Art/Dynamic/chest/model/x.gr2"),
        Some("chest")
    );
    for none in [
        "swtor_main_art_dynamic_hair_1/0123456789abcdef",
        "resources/art/dynamic/",
        "resources/art/dynamic/../model/x.gr2",
        "resources/art/dynamic/a b/x.gr2",
        "resources/art/dynamic/hair",
        "",
    ] {
        assert_eq!(slot_of(none), None, "{none:?}");
    }
}
