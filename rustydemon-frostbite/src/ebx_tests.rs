use super::*;
use crate::fixture::{
    ebx_material, EBX_FILE, EBX_ID_FIELD, EBX_IMPORT_FILE, EBX_IMPORT_INSTANCE, EBX_INSTANCE,
};

#[test]
fn a_file_gives_its_id_imports_and_instances() {
    let e = Ebx::parse(&ebx_material()).unwrap();
    assert_eq!(e.guid, EBX_FILE);
    assert_eq!(
        e.imports,
        [Import {
            file: EBX_IMPORT_FILE,
            instance: EBX_IMPORT_INSTANCE
        }]
    );
    let kinds: Vec<_> = e
        .instances
        .iter()
        .map(|i| i.object.type_name.as_str())
        .collect();
    assert_eq!(kinds, ["Material", "Tag", "Tag"]);
}

#[test]
fn only_the_first_run_of_instances_carries_ids() {
    let e = Ebx::parse(&ebx_material()).unwrap();
    assert_eq!(e.instances[0].guid, Some(EBX_INSTANCE));
    assert_eq!(e.instances[1].guid, None);
}

#[test]
fn fields_of_each_kind_read() {
    let e = Ebx::parse(&ebx_material()).unwrap();
    let m = &e.instances[0].object;
    assert_eq!(m.get("Weight"), Some(&Value::Float(0.5)));
    assert_eq!(m.get("Count"), Some(&Value::UInt(7)));
    assert_eq!(m.get("Mode"), Some(&Value::Enum("Mode_On".into())));
    assert_eq!(m.get("Texture"), Some(&Value::Import(0)));
    assert_eq!(m.get("Id"), Some(&Value::Guid(EBX_ID_FIELD)));
    assert_eq!(m.get("Flag"), Some(&Value::Bool(true)));
    assert_eq!(m.get("Tag"), Some(&Value::Instance(1)));
    assert_eq!(m.get("Label").and_then(Value::as_str), Some(""));
    assert_eq!(
        m.get("Tints").and_then(Value::as_array),
        Some(&[Value::Float(1.0), Value::Float(0.25)][..])
    );
    assert!(m.get("Nothing").is_none());
}

#[test]
fn a_base_classs_fields_sit_among_the_objects_own() {
    let e = Ebx::parse(&ebx_material()).unwrap();
    let m = &e.instances[0].object;
    assert_eq!(m.get("Name").and_then(Value::as_str), Some("body"));
    assert_eq!(m.type_name, "Material");
    assert!(m.get("$").is_none());
}

/// An instance aligned to four bytes has its fields counted from eight
/// bytes before it.
#[test]
fn four_byte_aligned_instances_read_their_fields() {
    let e = Ebx::parse(&ebx_material()).unwrap();
    let values: Vec<_> = e.instances[1..]
        .iter()
        .map(|i| i.object.get("Value").cloned())
        .collect();
    assert_eq!(values, [Some(Value::UInt(11)), Some(Value::UInt(22))]);
}

#[test]
fn the_id_reads_from_the_first_bytes_alone() {
    let raw = ebx_material();
    assert_eq!(file_guid(&raw[..64]), Some(EBX_FILE));
    assert_eq!(file_guid(&raw[..40]), None);
    assert_eq!(
        file_guid(b"not an asset description at all, but long enough to hold an id.."),
        None
    );
}

#[test]
fn the_imports_read_without_the_rest() {
    let raw = ebx_material();
    assert_eq!(import_files(&raw[..96]).unwrap(), [EBX_IMPORT_FILE]);
    assert!(
        import_files(&raw[..80]).is_err(),
        "cut inside the import list"
    );
}

#[test]
fn bytes_that_are_not_a_description_are_refused() {
    assert!(
        Ebx::parse(b"RIFF and then some more bytes to be long enough for a header....").is_err()
    );
    let mut swapped = ebx_material();
    swapped[..4].copy_from_slice(&[0x0F, 0xB2, 0xD1, 0xCE]);
    let err = Ebx::parse(&swapped).unwrap_err();
    assert!(err.to_string().contains("big-endian"), "{err}");
}

#[test]
fn a_file_cut_anywhere_is_an_error_not_a_panic() {
    let raw = ebx_material();
    for len in 0..raw.len() {
        assert!(Ebx::parse(&raw[..len]).is_err(), "cut at {len}");
    }
}

#[test]
fn a_reference_outside_the_file_is_an_error_not_a_panic() {
    let mut raw = ebx_material();
    // Point the array field at an array that is not there.
    let at = raw.len() - 8 - 8 - 4 - 4 - 4 - 16 - 4;
    raw[at..at + 4].copy_from_slice(&9u32.to_le_bytes());
    assert!(Ebx::parse(&raw).is_err());
}
