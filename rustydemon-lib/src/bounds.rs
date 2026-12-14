//! Checks on numbers a file states about itself.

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
