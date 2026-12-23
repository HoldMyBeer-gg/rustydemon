use super::*;
use crate::fixture::texture_resource as resource;

#[test]
fn a_header_gives_size_format_and_the_chunk_to_fetch() {
    let h = TextureHeader::parse(&resource(0x03, 512, 256, 3, &[131_072, 32_768, 8_192])).unwrap();
    assert_eq!((h.width, h.height, h.mips), (512, 256, 3));
    assert_eq!(h.format, 0x03);
    assert_eq!(h.chunk, [0xC4; 16]);
    assert_eq!(h.mip_sizes[..3], [131_072, 32_768, 8_192]);
    assert_eq!(h.group, "Characters");
    assert_eq!(h.format_name(), Some("DXT5"));
}

#[test]
fn a_short_resource_is_an_error_not_a_panic() {
    let mut res = resource(0x03, 4, 4, 1, &[16]);
    res.truncate(60);
    assert!(TextureHeader::parse(&res).is_err());
}

#[test]
fn a_dds_file_is_the_header_then_the_chunk() {
    let h = TextureHeader::parse(&resource(0x00, 8, 4, 1, &[16])).unwrap();
    let pixels = [7u8; 16];
    let dds = h.to_dds(&pixels).unwrap();
    assert_eq!(&dds[..4], b"DDS ");
    assert_eq!(dds.len(), 128 + 16);
    let u32_at = |at: usize| u32::from_le_bytes(dds[at..at + 4].try_into().unwrap());
    assert_eq!((u32_at(12), u32_at(16)), (4, 8), "height then width");
    assert_eq!(u32_at(28), 1, "mip count");
    assert_eq!(u32_at(80), 0x4, "a four letter code names the format");
    assert_eq!(&dds[84..88], b"DXT1");
    assert_eq!(&dds[128..], &pixels);
}

#[test]
fn two_channel_normal_maps_are_written_as_ati2() {
    let h = TextureHeader::parse(&resource(0x13, 4, 4, 1, &[16])).unwrap();
    assert_eq!(h.format_name(), Some("ATI2"));
    assert_eq!(&h.to_dds(&[0; 16]).unwrap()[84..88], b"ATI2");
}

#[test]
fn a_format_not_read_yet_is_named_by_its_number() {
    let h = TextureHeader::parse(&resource(0x2A, 4, 4, 1, &[64])).unwrap();
    assert_eq!(h.format_name(), None);
    let err = h.to_dds(&[0; 64]).unwrap_err();
    assert!(err.to_string().contains("0x2a"), "{err}");
}

#[test]
fn a_chunk_smaller_than_the_largest_mip_is_an_error() {
    let h = TextureHeader::parse(&resource(0x03, 8, 8, 1, &[64])).unwrap();
    assert!(h.to_dds(&[0; 10]).is_err());
}

#[test]
fn plain_four_byte_pixels_are_written_with_their_masks() {
    let h = TextureHeader::parse(&resource(0x0B, 2, 1, 1, &[8])).unwrap();
    let pixels = [1u8, 2, 3, 4, 5, 6, 7, 8];
    let dds = h.to_dds(&pixels).unwrap();
    let u32_at = |at: usize| u32::from_le_bytes(dds[at..at + 4].try_into().unwrap());
    assert_eq!(dds.len(), 128 + 8);
    assert_eq!(u32_at(8) & 0x8_0008, 0x8, "a row length, not a block size");
    assert_eq!(u32_at(20), 8, "bytes in a row");
    assert_eq!(u32_at(80), 0x41, "plain pixels with alpha");
    assert_eq!(u32_at(84), 0, "no four letter code");
    assert_eq!(u32_at(88), 32, "bits in a pixel");
    assert_eq!(
        [u32_at(92), u32_at(96), u32_at(100), u32_at(104)],
        [0xFF, 0xFF00, 0xFF_0000, 0xFF00_0000],
        "red is the first byte, alpha the last"
    );
    assert_eq!(&dds[128..], &pixels);
}

#[test]
fn plain_pixels_shorter_than_the_picture_are_an_error() {
    let h = TextureHeader::parse(&resource(0x0B, 4, 4, 1, &[64])).unwrap();
    assert!(h.to_dds(&[0; 63]).is_err());
}
