//! Checks on numbers a file states about itself.

// Not yet moved to checked indexing and arithmetic.
#![allow(clippy::indexing_slicing, clippy::arithmetic_side_effects)]

use crate::error::CascError;

/// The number of `each`-byte records a file says it holds.
///
/// An error unless the `left` bytes that remain can hold them, so the
/// number is safe to reserve memory by.
pub(crate) fn stated_count(
    stated: i64,
    left: u64,
    each: u64,
    what: &str,
) -> Result<usize, CascError> {
    let fits = u64::try_from(stated)
        .ok()
        .filter(|n| n.checked_mul(each).is_some_and(|bytes| bytes <= left))
        .and_then(|n| usize::try_from(n).ok());
    fits.ok_or_else(|| {
        CascError::InvalidData(format!(
            "{what}: {stated} records of {each} bytes do not fit in the {left} bytes left"
        ))
    })
}

/// Whether every list a WoW `.skin` file's header names fits in the file.
///
/// The skin reader in `wow-alchemy-m2` makes room for each list by its count
/// alone, so this has to hold before a skin is handed to it.
pub fn skin_lists_fit(bytes: &[u8]) -> Result<(), String> {
    // After the four-byte magic: (count, offset) pairs, each with the size of
    // one item: indices, triangles, bone indices, submeshes, batches; then
    // the largest bone count, then the shadow batches.
    const LISTS: [(usize, usize); 6] = [(4, 2), (12, 2), (20, 4), (28, 48), (36, 24), (48, 12)];
    for (at, size) in LISTS {
        let pair = at
            .checked_add(8)
            .and_then(|end| bytes.get(at..end))
            .ok_or("the skin file is too short for its header")?;
        let word = |i: usize| {
            u32::from_le_bytes([pair[i], pair[i + 1], pair[i + 2], pair[i + 3]]) as usize
        };
        let (count, offset) = (word(0), word(4));
        let fits = count
            .checked_mul(size)
            .and_then(|len| offset.checked_add(len))
            .is_some_and(|end| end <= bytes.len());
        if !fits {
            return Err(format!(
                "the skin lists {count} items at {offset}, past the end of its {} bytes",
                bytes.len()
            ));
        }
    }
    Ok(())
}

#[cfg(test)]
mod skin_tests {
    use super::skin_lists_fit;

    #[test]
    fn a_skin_whose_lists_do_not_fit_its_file_is_refused() {
        // A header naming two billion indices, in a 60-byte file.
        let mut skin = b"SKIN".to_vec();
        skin.extend(0x7FFF_FFFFu32.to_le_bytes());
        skin.resize(60, 0);
        assert!(skin_lists_fit(&skin).is_err());
        assert!(skin_lists_fit(b"SKIN").is_err());
        let mut empty = b"SKIN".to_vec();
        empty.resize(60, 0);
        assert!(skin_lists_fit(&empty).is_ok());
    }
}

#[cfg(test)]
mod tests {
    use super::stated_count;

    #[test]
    fn a_negative_count_is_an_error() {
        assert!(stated_count(-1, 1000, 24, "t").is_err());
    }

    #[test]
    fn a_count_the_file_cannot_hold_is_an_error() {
        assert!(stated_count(i64::from(i32::MAX), 1000, 24, "t").is_err());
        assert!(stated_count(42, 1000, 24, "t").is_err());
        assert!(stated_count(i64::MAX, u64::MAX, 24, "t").is_err());
    }

    #[test]
    fn a_count_that_fits_is_kept() {
        assert_eq!(stated_count(41, 1000, 24, "t").unwrap(), 41);
        assert_eq!(stated_count(0, 0, 24, "t").unwrap(), 0);
    }
}
