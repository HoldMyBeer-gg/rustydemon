//! Which languages a manifest's files are in, taken together.

use super::RootHandler;
use crate::types::{ContentFlags, LocaleFlags, Md5Hash, RootEntry};

/// A manifest of one entry per locale given.
struct Listed(Vec<RootEntry>);

fn listed(locales: &[LocaleFlags]) -> Listed {
    Listed(
        locales
            .iter()
            .map(|locale| RootEntry {
                ckey: Md5Hash::default(),
                locale: *locale,
                content: ContentFlags::NONE,
            })
            .collect(),
    )
}

impl RootHandler for Listed {
    fn count(&self) -> usize {
        self.0.len()
    }
    fn get_all_entries(&self, _hash: u64) -> &[RootEntry] {
        &[]
    }
    fn all_entries(&self) -> Box<dyn Iterator<Item = (u64, &RootEntry)> + '_> {
        Box::new(self.0.iter().map(|entry| (0, entry)))
    }
    fn hash_for_file_data_id(&self, _id: u32) -> Option<u64> {
        None
    }
    fn file_data_id_for_hash(&self, _hash: u64) -> Option<u32> {
        None
    }
}

#[test]
fn a_manifest_is_in_every_language_any_of_its_files_is_in() {
    let root = listed(&[
        LocaleFlags::EN_US | LocaleFlags::DE_DE,
        LocaleFlags::DE_DE,
        LocaleFlags::KO_KR,
    ]);
    assert_eq!(
        root.locales(),
        LocaleFlags::EN_US | LocaleFlags::DE_DE | LocaleFlags::KO_KR
    );
}

#[test]
fn a_manifest_of_no_files_is_in_no_language() {
    assert_eq!(listed(&[]).locales(), LocaleFlags::NONE);
}

#[test]
fn a_manifest_keeps_flags_that_name_no_language_it_knows() {
    let odd = LocaleFlags::from_bits_retain(0x8000_0000);
    assert_eq!(listed(&[odd, LocaleFlags::ALL]).locales(), LocaleFlags::ALL);
    assert_eq!(listed(&[odd]).locales(), odd);
}
