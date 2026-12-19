// Ported from SereniaBLPLib / LibSquish (libsquish.googlecode.com)

/// Selects which DXT variant to decompress.
///
/// Chosen by [`BlpFile::get_pixels`] based on the `alpha_size` and
/// `preferred_format` fields in the BLP header:
///
/// | `alpha_size` | `preferred_format` | Variant |
/// |---|---|---|
/// | `0` or `1` | any | [`Dxt1`](DxtFlags::Dxt1) |
/// | `> 1` | [`Dxt5`](crate::PixelFormat::Dxt5) | [`Dxt5`](DxtFlags::Dxt5) |
/// | `> 1` | anything else | [`Dxt3`](DxtFlags::Dxt3) |
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum DxtFlags {
    /// DXT1 (BC1): 8 bytes per 4×4 block, 0- or 1-bit alpha.
    Dxt1,
    /// DXT3 (BC2): 16 bytes per 4×4 block, explicit 4-bit alpha.
    Dxt3,
    /// DXT5 (BC3): 16 bytes per 4×4 block, interpolated 8-bit alpha.
    Dxt5,
}

/// Decompresses a DXT-compressed image into raw RGBA pixel data.
///
/// Returns `None` if `width * height * 4` overflows `usize`, which the caller
/// should surface as [`BlpError::ImageTooLarge`](crate::BlpError::ImageTooLarge).
///
/// Partial blocks (where the data ends before a full 8- or 16-byte block has
/// been read) are silently skipped: the corresponding pixels remain zeroed.
/// This matches the behaviour of the original SereniaBLPLib, where truncated
/// mipmap data produces a black region rather than a crash.
pub fn decompress_image(width: u32, height: u32, data: &[u8], flags: DxtFlags) -> Option<Vec<u8>> {
    let n_pixels = (width as usize).checked_mul(height as usize)?;
    let n_bytes = n_pixels.checked_mul(4)?;

    let mut rgba = vec![0u8; n_bytes];
    if n_bytes == 0 {
        return Some(rgba);
    }
    let bytes_per_block: usize = if flags == DxtFlags::Dxt1 { 8 } else { 16 };
    // Skip incomplete blocks rather than indexing out of bounds.
    let mut blocks = data.chunks_exact(bytes_per_block);

    // One row of blocks covers a band of four pixel rows; the last band may
    // hold fewer.
    let row_bytes = (width as usize).checked_mul(4)?;
    let band_bytes = row_bytes.saturating_mul(4);

    'image: for band in rgba.chunks_mut(band_bytes) {
        for x_bytes in (0..row_bytes).step_by(16) {
            let Some(target_rgba) = blocks.next().and_then(|b| decompress_block(b, flags)) else {
                break 'image;
            };

            // Copy only the pixels that fall inside the image boundary.
            // For images whose dimensions are not multiples of 4, the block
            // may extend beyond the right or bottom edge.
            let rows = band.chunks_exact_mut(row_bytes);
            for (row, src) in rows.zip(target_rgba.as_chunks::<16>().0) {
                let dst = row.iter_mut().skip(x_bytes);
                for (d, s) in dst.zip(src) {
                    *d = *s;
                }
            }
        }
    }

    Some(rgba)
}

// ── Block decompression ───────────────────────────────────────────────────────

/// Decompresses one 4×4 block into 64 bytes of RGBA data.
///
/// For DXT3 and DXT5 the first 8 bytes of the block contain alpha information;
/// the colour data begins at byte 8. For DXT1 the colour data starts at byte 0.
///
/// Returns `None` if `block` is shorter than the variant needs.
fn decompress_block(block: &[u8], flags: DxtFlags) -> Option<[u8; 64]> {
    let mut rgba = [0u8; 64]; // 4 bytes × 16 pixels per 4×4 block
    match flags {
        DxtFlags::Dxt1 => decompress_color(&mut rgba, block.first_chunk()?, true),
        DxtFlags::Dxt3 => {
            let (alpha, colour) = block.split_first_chunk::<8>()?;
            decompress_color(&mut rgba, colour.first_chunk()?, false);
            decompress_alpha_dxt3(&mut rgba, alpha);
        }
        DxtFlags::Dxt5 => {
            let (alpha, colour) = block.split_first_chunk::<8>()?;
            decompress_color(&mut rgba, colour.first_chunk()?, false);
            decompress_alpha_dxt5(&mut rgba, alpha);
        }
    }
    Some(rgba)
}

// ── Color decompression ───────────────────────────────────────────────────────

/// Sum of two 8-bit values, each times a small weight. The weights used here
/// add up to 7 at most, so the sum always fits.
fn weigh(c: u8, c_weight: u32, d: u8, d_weight: u32) -> u32 {
    let c = u32::from(c).saturating_mul(c_weight);
    let d = u32::from(d).saturating_mul(d_weight);
    c.saturating_add(d)
}

/// Unpacks one RGB565-encoded endpoint into an opaque RGBA colour.
fn unpack565(value: u16) -> [u8; 4] {
    // Expand 5-6-5 components to 8-bit by replicating the high bits into the low bits.
    let red = ((value >> 11) & 0x1F) as u8;
    let green = ((value >> 5) & 0x3F) as u8;
    let blue = (value & 0x1F) as u8;

    [
        (red << 3) | (red >> 2),
        (green << 2) | (green >> 4),
        (blue << 3) | (blue >> 2),
        255,
    ]
}

/// Decompresses the 8-byte colour portion of any DXT block.
///
/// Builds a 4-colour codebook from two RGB565 endpoints, then maps 2-bit
/// per-pixel indices to RGBA values.
///
/// When `is_dxt1 && endpoint0 <= endpoint1`, the fourth codebook entry is
/// transparent black (the "punch-through alpha" mode of DXT1).
fn decompress_color(rgba: &mut [u8; 64], block: &[u8; 8], is_dxt1: bool) {
    let [a_lo, a_hi, b_lo, b_hi, packed_indices @ ..] = *block;
    // The raw 16-bit endpoints are compared to select the codebook.
    let a = u16::from_le_bytes([a_lo, a_hi]);
    let b = u16::from_le_bytes([b_lo, b_hi]);
    let c = unpack565(a);
    let d = unpack565(b);

    let (code2, code3) = if is_dxt1 && a <= b {
        // Punch-through alpha: midpoint colour + transparent black.
        let mid = |c: u8, d: u8| (weigh(c, 1, d, 1) / 2) as u8;
        (
            [mid(c[0], d[0]), mid(c[1], d[1]), mid(c[2], d[2]), 255],
            [0, 0, 0, 0],
        )
    } else {
        // Standard: two interpolated colours.
        let near = |c: u8, d: u8| (weigh(c, 2, d, 1) / 3) as u8;
        (
            [near(c[0], d[0]), near(c[1], d[1]), near(c[2], d[2]), 255],
            [near(d[0], c[0]), near(d[1], c[1]), near(d[2], c[2]), 255],
        )
    };

    // Unpack the 16 2-bit indices (4 bytes, 4 indices per byte, LSB first).
    let rows = rgba.as_chunks_mut::<16>().0;
    for (row, packed) in rows.iter_mut().zip(packed_indices) {
        let mut bits = packed;
        for px in row.as_chunks_mut::<4>().0 {
            *px = match bits & 0x3 {
                0 => c,
                1 => d,
                2 => code2,
                _ => code3,
            };
            bits >>= 2;
        }
    }
}

// ── Alpha decompression ───────────────────────────────────────────────────────

/// Decompresses the 8-byte DXT3 alpha block.
///
/// Each byte contains two 4-bit alpha values. They are expanded to 8-bit by
/// duplicating the nibble into both the high and low halves of the output byte:
/// `lo | (lo << 4)` and `hi | (hi >> 4)`.
fn decompress_alpha_dxt3(rgba: &mut [u8; 64], alpha: &[u8; 8]) {
    // Each byte covers two pixels, so eight bytes of output.
    let pairs = rgba.as_chunks_mut::<8>().0;
    for ([_, _, _, first, _, _, _, second], quant) in pairs.iter_mut().zip(alpha) {
        let lo = quant & 0x0F;
        let hi = quant & 0xF0;
        *first = lo | (lo << 4);
        *second = hi | (hi >> 4);
    }
}

/// Decompresses the 8-byte DXT5 alpha block.
///
/// Two 8-bit endpoint values are followed by 6 bytes of packed 3-bit indices
/// (8 indices per 3-byte group, 16 indices total). The endpoints define an
/// interpolated codebook of up to 8 values:
///
/// * If `alpha0 <= alpha1`: 5-value codebook plus explicit `0` and `255`.
/// * If `alpha0 > alpha1`: 7-value interpolated codebook.
fn decompress_alpha_dxt5(rgba: &mut [u8; 64], alpha: &[u8; 8]) {
    let [alpha0, alpha1, packed_indices @ ..] = *alpha;

    let mix = |w0: u32, w1: u32| weigh(alpha0, w0, alpha1, w1);
    let codes: [u8; 8] = if alpha0 <= alpha1 {
        [
            alpha0,
            alpha1,
            (mix(4, 1) / 5) as u8,
            (mix(3, 2) / 5) as u8,
            (mix(2, 3) / 5) as u8,
            (mix(1, 4) / 5) as u8,
            0,
            255,
        ]
    } else {
        [
            alpha0,
            alpha1,
            (mix(6, 1) / 7) as u8,
            (mix(5, 2) / 7) as u8,
            (mix(4, 3) / 7) as u8,
            (mix(3, 4) / 7) as u8,
            (mix(2, 5) / 7) as u8,
            (mix(1, 6) / 7) as u8,
        ]
    };

    // Decode 16 three-bit indices packed into 6 bytes (2 groups of 3 bytes).
    let halves = rgba.as_chunks_mut::<32>().0;
    let groups = packed_indices.as_chunks::<3>().0;
    for (half, &[b0, b1, b2]) in halves.iter_mut().zip(groups) {
        let mut value = u32::from_le_bytes([b0, b1, b2, 0]);
        for px in half.as_chunks_mut::<4>().0 {
            px[3] = match value & 0x07 {
                0 => codes[0],
                1 => codes[1],
                2 => codes[2],
                3 => codes[3],
                4 => codes[4],
                5 => codes[5],
                6 => codes[6],
                _ => codes[7],
            };
            value >>= 3;
        }
    }
}
