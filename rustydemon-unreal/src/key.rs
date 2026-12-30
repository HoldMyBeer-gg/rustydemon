//! The AES-256 key a pak's index and files are encrypted with.

use aes::cipher::{Array, BlockCipherDecrypt, KeyInit};
use hex_literal::hex;

use crate::{Dialect, PakError};

/// AES works on blocks of this many bytes.
pub const BLOCK: usize = 16;

/// An AES-256 key.
#[derive(Clone, PartialEq, Eq)]
pub struct Key([u8; 32]);

// A key is not for logs.
impl std::fmt::Debug for Key {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Key(..)")
    }
}

impl Key {
    pub const fn new(bytes: [u8; 32]) -> Self {
        Key(bytes)
    }

    /// Read a key as people post them: 64 hex digits, with or without a
    /// leading `0x`, with space around it.
    pub fn from_hex(text: &str) -> Result<Self, PakError> {
        let bad = || PakError::Malformed("a key is 64 hex digits".into());
        let text = text.trim();
        let digits = text
            .strip_prefix("0x")
            .or_else(|| text.strip_prefix("0X"))
            .unwrap_or(text)
            .as_bytes();
        let (pairs, rest) = digits.as_chunks::<2>();
        if pairs.len() != 32 || !rest.is_empty() {
            return Err(bad());
        }
        let nibble = |c: u8| {
            char::from(c)
                .to_digit(16)
                .and_then(|d| u8::try_from(d).ok())
        };
        let mut key = [0u8; 32];
        for (byte, [high, low]) in key.iter_mut().zip(pairs) {
            let (high, low) = nibble(*high).zip(nibble(*low)).ok_or_else(bad)?;
            *byte = high << 4 | low;
        }
        Ok(Key(key))
    }

    /// The key of a game whose key is public knowledge.
    pub const fn known(dialect: Dialect) -> Option<Self> {
        match dialect {
            Dialect::Stock => None,
            Dialect::TorchlightInfinite => Some(Key(hex!(
                "4F17B93C3F6BC5566B505A9445EE2F620C6FBB4EF99AFD7AD6F50F361C1B34E0"
            ))),
        }
    }

    /// Decrypt `data` in place.  Each block of 16 bytes stands alone.
    pub fn decrypt(&self, data: &mut [u8]) -> Result<(), PakError> {
        let cipher = aes::Aes256::new(&Array::from(self.0));
        let (blocks, rest) = data.as_chunks_mut::<BLOCK>();
        if !rest.is_empty() {
            return Err(PakError::Malformed(
                "encrypted data is not a whole number of blocks".into(),
            ));
        }
        for block in blocks {
            let mut b = Array::from(*block);
            cipher.decrypt_block(&mut b);
            *block = b.into();
        }
        Ok(())
    }

    /// Encrypt `data` in place, for building test archives.
    #[cfg(any(test, feature = "fixture"))]
    pub fn encrypt(&self, data: &mut [u8]) -> Result<(), PakError> {
        use aes::cipher::BlockCipherEncrypt;
        let cipher = aes::Aes256::new(&Array::from(self.0));
        let (blocks, rest) = data.as_chunks_mut::<BLOCK>();
        if !rest.is_empty() {
            return Err(PakError::Malformed("not a whole number of blocks".into()));
        }
        for block in blocks {
            let mut b = Array::from(*block);
            cipher.encrypt_block(&mut b);
            *block = b.into();
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HEX: &str = "000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f";

    fn key() -> Key {
        Key::from_hex(HEX).unwrap()
    }

    #[test]
    fn reads_hex_in_the_forms_people_post() {
        let plain = key();
        assert_eq!(Key::from_hex(&format!("0x{HEX}")).unwrap(), plain);
        assert_eq!(
            Key::from_hex(&format!("  0X{}\n", HEX.to_uppercase())).unwrap(),
            plain
        );
        assert_eq!(plain, Key::new(std::array::from_fn(|i| i as u8)));
    }

    #[test]
    fn refuses_hex_that_is_not_a_key() {
        for bad in [
            "",
            "0x",
            "00",
            &HEX[1..],
            &format!("{HEX}00"),
            &HEX.replace('a', "g"),
            "0x0x00",
        ] {
            assert!(Key::from_hex(bad).is_err(), "{bad:?} was taken as a key");
        }
        // Signs and other marks a number parser would let through.
        assert!(Key::from_hex(&format!("+{}", &HEX[1..])).is_err());
        assert!(Key::from_hex(&"é".repeat(32)).is_err());
    }

    /// The AES-256 example of FIPS 197, appendix C.3.
    #[test]
    fn decrypts_the_standard_example() {
        let mut block = hex!("8ea2b7ca516745bfeafc49904b496089");
        key().decrypt(&mut block).unwrap();
        assert_eq!(block, hex!("00112233445566778899aabbccddeeff"));
    }

    #[test]
    fn each_block_stands_alone() {
        let mut two = [hex!("8ea2b7ca516745bfeafc49904b496089"); 2].concat();
        key().decrypt(&mut two).unwrap();
        assert_eq!(two, [hex!("00112233445566778899aabbccddeeff"); 2].concat());
    }

    #[test]
    fn decrypt_undoes_encrypt() {
        let plain: Vec<u8> = (0..64).collect();
        let mut data = plain.clone();
        key().encrypt(&mut data).unwrap();
        assert_ne!(data, plain);
        key().decrypt(&mut data).unwrap();
        assert_eq!(data, plain);
    }

    #[test]
    fn nothing_decrypts_to_nothing() {
        key().decrypt(&mut []).unwrap();
    }

    #[test]
    fn a_part_block_is_refused() {
        for len in [1, 15, 17, 31] {
            assert!(
                key().decrypt(&mut vec![0; len]).is_err(),
                "{len} bytes were decrypted"
            );
        }
    }

    #[test]
    fn the_debug_form_does_not_show_the_key() {
        assert_eq!(format!("{:?}", key()), "Key(..)");
    }

    #[test]
    fn torchlight_infinite_has_a_known_key_and_stock_has_none() {
        assert!(Key::known(Dialect::TorchlightInfinite).is_some());
        assert!(Key::known(Dialect::Stock).is_none());
    }
}
