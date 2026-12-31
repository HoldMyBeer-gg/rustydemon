//! An `AnimSequence` object: for each bone it moves, where the bone is
//! and how it is turned at each key.
//!
//! After the object's [`properties`](mod@crate::properties), of which
//! `SequenceLength` is its length in seconds, and the flag for an id
//! that follows them:
//!
//! ```text
//! [16]  an id
//! [2]   flags for what was left out of the cooked data
//! i32   1 when the compressed keys follow
//! i32   unused here
//! u32   count of tracks, each the i32 place of its bone in the skeleton
//! u32   count of curve names: none are read here
//! u32   size of the stream
//! i32   unused here
//!       the stream
//! str   the name of what packed the bones
//! str   the name of what packed the curves
//! u32   size of the curves' data, and the data
//! i32   count of frames
//! [4]   how keys are packed: the first byte is 2 when each track says
//!       for itself
//! u32   size of the keys in the stream
//! u32   count of offsets: two for a track
//! u32   count of scale offsets
//! u32   unused here
//! ```
//!
//! The stream is the offsets, an i32 each: for every track where its
//! translation starts and where its rotation starts, counted from the
//! start of the keys, or below zero for none.  Then the scale offsets,
//! then the keys.
//!
//! A run of keys starts with a u32: the format in its top four bits, four
//! flags below them and the count of keys in the low 24.  Flags 1, 2 and
//! 4 say that X, Y and Z are stored; a part not stored is zero.  Flag 8
//! says that after the keys, at the next offset that divides by four, the
//! frame of each key follows as a u8, or a u16 for more than 255 frames.
//! Without it the keys are spread evenly over the frames.
//!
//! | format | a key |
//! |---|---|
//! | 1 | a float for each part stored |
//! | 2 | a u16 for each part stored |
//! | 3 | a low value and a range as floats for each part stored, in front of all keys; then one u32 a key, three parts packed |
//! | 4 | one u32, three parts packed |
//! | 6 | nothing: no turn, or no move |
//!
//! A rotation is a quaternion's X, Y and Z; W is what makes its length
//! one.

use crate::{bytes::Bytes, properties, PakError};

/// The most tracks one animation is read with.
pub const MAX_TRACKS: usize = 4096;
/// The most keys one track is read with.
pub const MAX_KEYS: usize = 100_000;

/// The keys of one thing a track moves: the frame of each, and its value.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Keys<const N: usize> {
    pub frames: Vec<f32>,
    pub values: Vec<[f32; N]>,
}

/// What an animation does to one bone.
#[derive(Debug, Clone, PartialEq)]
pub struct Track {
    /// The bone's place in the skeleton the animation was made for.
    pub bone: usize,
    /// Where the bone is, relative to its parent.  `None` when the
    /// animation does not say.
    pub translation: Option<Keys<3>>,
    /// How it is turned, as a quaternion: x, y, z, w.
    pub rotation: Option<Keys<4>>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Animation {
    pub frames: usize,
    pub seconds: f32,
    pub tracks: Vec<Track>,
    /// The skeleton whose bones the tracks number, as an object of the
    /// package; 0 when the animation does not say.
    pub skeleton: i32,
}

fn bad(what: impl Into<String>) -> PakError {
    PakError::Malformed(what.into())
}

fn unsupported(what: &str) -> PakError {
    PakError::Unsupported(what.into())
}

fn wide(n: u32) -> Result<usize, PakError> {
    usize::try_from(n).map_err(|_| bad("a size too big to hold"))
}

impl Animation {
    /// Read an animation from its object's data, with the package's
    /// names.
    pub fn parse(names: &[String], data: &[u8]) -> Result<Animation, PakError> {
        let r = &mut Bytes::new(data);
        let mut seconds = 0.0;
        let mut skeleton = 0;
        for property in properties::read(names, r)? {
            if property.name == "SequenceLength" && property.kind == "FloatProperty" {
                let bytes: [u8; 4] = property
                    .value
                    .try_into()
                    .map_err(|_| bad("a length of the wrong size"))?;
                seconds = f32::from_le_bytes(bytes);
            }
            if property.name == "Skeleton" && property.kind == "ObjectProperty" {
                let bytes: [u8; 4] = property
                    .value
                    .try_into()
                    .map_err(|_| bad("a skeleton of the wrong size"))?;
                skeleton = i32::from_le_bytes(bytes);
            }
        }
        if r.i32()? != 0 {
            r.take(16)?;
        }
        r.take(16)?;
        r.take(2)?;
        if r.i32()? == 0 {
            return Err(unsupported("animations without their packed keys"));
        }
        r.take(4)?;
        let count = r.count(4)?;
        if count > MAX_TRACKS {
            return Err(bad(format!("{count} tracks")));
        }
        let mut bones = Vec::with_capacity(count);
        for _ in 0..count {
            let bone = r.i32()?;
            bones.push(usize::try_from(bone).map_err(|_| bad(format!("a track for bone {bone}")))?);
        }
        if r.u32()? != 0 {
            return Err(unsupported("animations with curves"));
        }
        let size = wide(r.u32()?)?;
        r.take(4)?;
        let stream = r.take(size)?;
        r.string()?;
        r.string()?;
        let curves = wide(r.u32()?)?;
        r.take(curves)?;
        let frames = usize::try_from(r.i32()?)
            .ok()
            .filter(|f| *f > 0)
            .ok_or_else(|| bad("an animation of no frames"))?;
        let [packing, _, _, _] = r.array()?;
        if packing != 2 {
            return Err(unsupported(
                "animations whose tracks do not each say how they are packed",
            ));
        }
        let keys_size = wide(r.u32()?)?;
        let offsets = wide(r.u32()?)?;
        let scales = wide(r.u32()?)?;
        r.take(4)?;

        // The stream: the offsets, the scale offsets, then the keys.
        let in_front = offsets
            .checked_add(scales)
            .and_then(|n| n.checked_mul(4))
            .ok_or_else(|| bad("offsets too many to count"))?;
        if count.checked_mul(2) != Some(offsets)
            || in_front.checked_add(keys_size) != Some(stream.len())
        {
            return Err(bad("the stream is not laid out as its sizes say"));
        }
        let stream = &mut Bytes::new(stream);
        let mut starts = Vec::with_capacity(offsets);
        for _ in 0..offsets {
            starts.push(stream.i32()?);
        }
        stream.take(scales.checked_mul(4).ok_or_else(|| bad("scale offsets"))?)?;
        let keys = stream.peek();

        let mut tracks = Vec::with_capacity(count);
        for (bone, pair) in bones.into_iter().zip(starts.as_chunks::<2>().0) {
            let [translation, rotation] = *pair;
            let translation = match usize::try_from(translation) {
                Ok(at) => Some(run(keys, at, frames, false)?),
                Err(_) => None,
            };
            let rotation = match usize::try_from(rotation) {
                Ok(at) => {
                    let moved = run(keys, at, frames, true)?;
                    Some(Keys {
                        frames: moved.frames,
                        values: moved.values.into_iter().map(with_w).collect(),
                    })
                }
                Err(_) => None,
            };
            tracks.push(Track {
                bone,
                translation,
                rotation,
            });
        }
        Ok(Animation {
            frames,
            seconds,
            tracks,
            skeleton,
        })
    }
}

/// A quaternion from its X, Y and Z: W is what makes it one long.
fn with_w([x, y, z]: [f32; 3]) -> [f32; 4] {
    let w = (1.0 - x * x - y * y - z * z).max(0.0).sqrt();
    [x, y, z, w]
}

/// The three parts packed in a u32, each from -1 to 1.
fn unpacked(p: u32, rotation: bool) -> [f32; 3] {
    // 11 bits, 11 bits and 10: the last ten are 0..=1022 around 511.
    let part = |bits: u32, middle: u16| {
        (f32::from(u16::try_from(bits).unwrap_or(0)) - f32::from(middle)) / f32::from(middle)
    };
    let (top, mid, low) = (
        part(p >> 21, 1023),
        part((p >> 10) & 0x7FF, 1023),
        part(p & 0x3FF, 511),
    );
    if rotation {
        [top, mid, low]
    } else {
        [low, mid, top]
    }
}

/// The run of keys that starts `at` bytes into `keys`.
fn run(keys: &[u8], at: usize, frames: usize, rotation: bool) -> Result<Keys<3>, PakError> {
    let from = keys
        .get(at..)
        .ok_or_else(|| bad("a track starts past the end of the keys"))?;
    let r = &mut Bytes::new(from);
    let header = r.u32()?;
    let (format, flags) = (header >> 28, (header >> 24) & 0xF);
    let count = wide(header & 0x00FF_FFFF)?;
    if count == 0 || count > MAX_KEYS {
        return Err(bad(format!("a track of {count} keys")));
    }
    let stored = [flags & 1 != 0, flags & 2 != 0, flags & 4 != 0];
    let parts = stored.iter().filter(|s| **s).count();

    let mut low = [0.0f32; 3];
    let mut range = [0.0f32; 3];
    let each = match format {
        1 => parts.saturating_mul(4),
        2 => parts.saturating_mul(2),
        3 => {
            for ((low, range), stored) in low.iter_mut().zip(&mut range).zip(stored) {
                if stored {
                    *low = r.f32()?;
                    *range = r.f32()?;
                }
            }
            4
        }
        4 => 4,
        6 => {
            return Ok(Keys {
                frames: vec![0.0],
                values: vec![[0.0; 3]],
            })
        }
        _ => return Err(unsupported(&format!("keys packed in format {format}"))),
    };
    if count.checked_mul(each).is_none_or(|bytes| bytes > r.left()) {
        return Err(bad(format!("{count} keys do not fit in what is left")));
    }

    let mut values = Vec::with_capacity(count);
    for _ in 0..count {
        let mut value = [0.0f32; 3];
        match format {
            1 => {
                for (v, stored) in value.iter_mut().zip(stored) {
                    if stored {
                        *v = r.f32()?;
                    }
                }
            }
            2 => {
                for (v, stored) in value.iter_mut().zip(stored) {
                    if stored {
                        let raw = f32::from(r.u16()?);
                        *v = if rotation {
                            (raw - 32767.0) / 32767.0
                        } else {
                            (raw - 255.0) / 128.0
                        };
                    }
                }
            }
            _ => {
                let raw = unpacked(r.u32()?, rotation);
                for ((v, raw), (low, range)) in value.iter_mut().zip(raw).zip(low.iter().zip(range))
                {
                    *v = if format == 3 { raw * range + low } else { raw };
                }
            }
        }
        values.push(value);
    }

    let last = frames.saturating_sub(1);
    let frames_of: Vec<f32> = if count == 1 {
        vec![0.0]
    } else if flags & 8 != 0 {
        // The frames start where the offset among the keys divides by 4.
        let here = at.saturating_add(from.len().saturating_sub(r.left()));
        r.take(here.next_multiple_of(4).saturating_sub(here))?;
        let mut out = Vec::with_capacity(count);
        for _ in 0..count {
            out.push(if frames > 255 {
                f32::from(r.u16()?)
            } else {
                let [frame] = r.array()?;
                f32::from(frame)
            });
        }
        out
    } else {
        // Spread evenly from the first frame to the last.  Counts this
        // small are whole numbers as floats.
        let step = last as f32 / count.saturating_sub(1) as f32;
        (0..count).map(|i| i as f32 * step).collect()
    };
    Ok(Keys {
        frames: frames_of,
        values,
    })
}

/// Builds animations for tests.
#[cfg(any(test, feature = "fixture"))]
#[allow(clippy::arithmetic_side_effects, clippy::indexing_slicing)]
pub mod fixture {
    use crate::properties::fixture::{name, property};

    /// The names an animation's data refers to.
    pub const NAMES: [&str; 5] = [
        "None",
        "SequenceLength",
        "FloatProperty",
        "Skeleton",
        "ObjectProperty",
    ];

    /// The u32 a run of keys starts with.
    pub fn header(format: u32, flags: u32, keys: u32) -> Vec<u8> {
        (format << 28 | flags << 24 | keys).to_le_bytes().to_vec()
    }

    /// Format 1: floats.  `flags` says which parts of each key are stored.
    pub fn floats(flags: u32, keys: &[[f32; 3]]) -> Vec<u8> {
        let mut out = header(1, flags, keys.len() as u32);
        for key in keys {
            for (i, part) in key.iter().enumerate() {
                if flags & (1 << i) != 0 {
                    out.extend(part.to_le_bytes());
                }
            }
        }
        out
    }

    /// Format 2: a u16 for each part.
    pub fn shorts(flags: u32, keys: &[[u16; 3]]) -> Vec<u8> {
        let mut out = header(2, flags, keys.len() as u32);
        for key in keys {
            for (i, part) in key.iter().enumerate() {
                if flags & (1 << i) != 0 {
                    out.extend(part.to_le_bytes());
                }
            }
        }
        out
    }

    /// Formats 3 and 4: a u32 a key, after a low value and a range for
    /// each part stored when `ranges` is given.
    pub fn packed(flags: u32, ranges: Option<&[(f32, f32)]>, keys: &[u32]) -> Vec<u8> {
        let format = if ranges.is_some() { 3 } else { 4 };
        let mut out = header(format, flags, keys.len() as u32);
        for (low, range) in ranges.unwrap_or(&[]) {
            out.extend(low.to_le_bytes());
            out.extend(range.to_le_bytes());
        }
        for key in keys {
            out.extend(key.to_le_bytes());
        }
        out
    }

    /// Format 6: nothing stored.
    pub fn identity() -> Vec<u8> {
        header(6, 0, 1)
    }

    /// A run of keys with the frame of each after it.  `at` is where the
    /// run starts among the keys, which the padding depends on.
    pub fn timed(mut run: Vec<u8>, at: usize, frames: &[u16], wide: bool) -> Vec<u8> {
        run[3] |= 0x08;
        while (at + run.len()) % 4 != 0 {
            run.push(0x55);
        }
        for f in frames {
            match wide {
                true => run.extend(f.to_le_bytes()),
                false => run.push(*f as u8),
            }
        }
        run
    }

    /// A track: its bone, and its translation and rotation as runs of
    /// keys.
    pub type TrackSpec = (i32, Option<Vec<u8>>, Option<Vec<u8>>);

    /// What goes around the stream.
    pub struct Spec<'a> {
        pub frames: i32,
        pub seconds: f32,
        /// How keys are packed: 2 for each track on its own.
        pub packing: u8,
        pub tracks: &'a [TrackSpec],
    }

    /// An animation's data.  Every run of keys starts at an offset that
    /// divides by four.
    pub fn animation(spec: &Spec) -> Vec<u8> {
        animation_of(spec, None)
    }

    /// The same, naming its skeleton as an object of the package.
    pub fn animation_of(spec: &Spec, skeleton: Option<i32>) -> Vec<u8> {
        let mut keys: Vec<u8> = Vec::new();
        let mut offsets: Vec<i32> = Vec::new();
        for (_, translation, rotation) in spec.tracks {
            for run in [translation, rotation] {
                match run {
                    Some(run) => {
                        while keys.len() % 4 != 0 {
                            keys.push(0);
                        }
                        offsets.push(keys.len() as i32);
                        keys.extend(run);
                    }
                    None => offsets.push(-1),
                }
            }
        }
        let scales = spec.tracks.len();
        let mut stream: Vec<u8> = offsets.iter().flat_map(|o| o.to_le_bytes()).collect();
        stream.extend((-1i32).to_le_bytes().repeat(scales));
        stream.extend(&keys);

        let mut out = property(1, 2, &[], &spec.seconds.to_le_bytes());
        if let Some(object) = skeleton {
            out.extend(property(3, 4, &[], &object.to_le_bytes()));
        }
        out.extend(name(0));
        out.extend(0i32.to_le_bytes());
        out.extend([0xAB; 16]);
        out.extend([1, 0]);
        out.extend(1i32.to_le_bytes());
        out.extend(0i32.to_le_bytes());
        out.extend((spec.tracks.len() as u32).to_le_bytes());
        for (bone, _, _) in spec.tracks {
            out.extend(bone.to_le_bytes());
        }
        out.extend(0u32.to_le_bytes());
        out.extend((stream.len() as u32).to_le_bytes());
        out.extend(0i32.to_le_bytes());
        out.extend(&stream);
        for codec in ["Bones", "Curves"] {
            out.extend((codec.len() as i32 + 1).to_le_bytes());
            out.extend(codec.as_bytes());
            out.push(0);
        }
        out.extend(3u32.to_le_bytes());
        out.extend([0xCC; 3]);
        out.extend(spec.frames.to_le_bytes());
        out.extend([spec.packing, 0, 0, 0]);
        out.extend((keys.len() as u32).to_le_bytes());
        out.extend((offsets.len() as u32).to_le_bytes());
        out.extend((scales as u32).to_le_bytes());
        out.extend(0u32.to_le_bytes());
        out
    }
}

#[cfg(test)]
mod tests {
    use super::fixture::*;
    use super::*;

    fn names() -> Vec<String> {
        NAMES.map(String::from).to_vec()
    }

    #[test]
    fn says_which_skeleton_its_tracks_number() {
        let spec = Spec {
            frames: 1,
            seconds: 1.0,
            packing: 2,
            tracks: &[],
        };
        let said = Animation::parse(&names(), &animation_of(&spec, Some(-3))).unwrap();
        assert_eq!(said.skeleton, -3);
        let unsaid = Animation::parse(&names(), &animation(&spec)).unwrap();
        assert_eq!(unsaid.skeleton, 0);
        // Cut short anywhere, it is refused.
        let data = animation_of(&spec, Some(-3));
        for len in 0..40 {
            assert!(Animation::parse(&names(), &data[..len]).is_err(), "{len}");
        }
    }

    fn read(frames: i32, tracks: &[TrackSpec]) -> Result<Animation, PakError> {
        Animation::parse(
            &names(),
            &animation(&Spec {
                frames,
                seconds: 1.5,
                packing: 2,
                tracks,
            }),
        )
    }

    /// The rotation keys of a one-track animation of 11 frames.
    fn rotation(run: Vec<u8>) -> Keys<4> {
        let a = read(11, &[(0, None, Some(run))]).unwrap();
        a.tracks[0].rotation.clone().unwrap()
    }

    fn translation(run: Vec<u8>) -> Keys<3> {
        let a = read(11, &[(0, Some(run), None)]).unwrap();
        a.tracks[0].translation.clone().unwrap()
    }

    #[test]
    fn reads_the_length_and_each_track() {
        let a = read(
            11,
            &[
                (4, Some(floats(7, &[[1.0, 2.0, 3.0]])), Some(identity())),
                (9, None, None),
            ],
        )
        .unwrap();
        assert_eq!((a.frames, a.seconds), (11, 1.5));
        assert_eq!(a.tracks.len(), 2);
        assert_eq!(a.tracks[0].bone, 4);
        assert_eq!(
            a.tracks[0].translation,
            Some(Keys {
                frames: vec![0.0],
                values: vec![[1.0, 2.0, 3.0]]
            })
        );
        assert_eq!(
            a.tracks[0].rotation,
            Some(Keys {
                frames: vec![0.0],
                values: vec![[0.0, 0.0, 0.0, 1.0]]
            })
        );
        assert_eq!(
            a.tracks[1],
            Track {
                bone: 9,
                translation: None,
                rotation: None
            }
        );
    }

    #[test]
    fn keys_without_frames_are_spread_evenly() {
        let keys = translation(floats(7, &[[0.0; 3], [1.0; 3], [2.0; 3]]));
        assert_eq!(keys.frames, [0.0, 5.0, 10.0]);
        assert_eq!(keys.values[2], [2.0; 3]);
    }

    #[test]
    fn a_part_not_stored_is_zero() {
        // Only Y, then only X and Z.
        let keys = translation(floats(2, &[[9.0, 4.0, 9.0]]));
        assert_eq!(keys.values, [[0.0, 4.0, 0.0]]);
        let keys = translation(floats(5, &[[6.0, 9.0, 7.0]]));
        assert_eq!(keys.values, [[6.0, 0.0, 7.0]]);
    }

    #[test]
    fn w_makes_a_rotation_one_long() {
        let keys = rotation(floats(
            7,
            &[[0.6, 0.0, 0.0], [0.0, 0.0, 0.0], [1.0, 1.0, 1.0]],
        ));
        assert_eq!(keys.values[0], [0.6, 0.0, 0.0, 0.8]);
        assert_eq!(keys.values[1], [0.0, 0.0, 0.0, 1.0]);
        // Parts already longer than one leave nothing for W.
        assert_eq!(keys.values[2][3], 0.0);
    }

    #[test]
    fn reads_keys_of_sixteen_bits() {
        let keys = rotation(shorts(7, &[[32767, 65534, 0]]));
        assert_eq!(keys.values[0][..3], [0.0, 1.0, -1.0]);
        let keys = translation(shorts(7, &[[255, 383, 127]]));
        assert_eq!(keys.values, [[0.0, 1.0, -1.0]]);
        let keys = translation(shorts(4, &[[9, 9, 511]]));
        assert_eq!(keys.values, [[0.0, 0.0, 2.0]]);
    }

    #[test]
    fn reads_packed_keys() {
        // A rotation keeps X in the top 11 bits, then Y, then Z in 10.
        let key = 2046 << 21 | 1023 << 10 | 511;
        assert_eq!(
            rotation(packed(7, None, &[key])).values[0][..3],
            [1.0, 0.0, 0.0]
        );
        let key = 1023 << 21 | 1022;
        assert_eq!(
            rotation(packed(7, None, &[key])).values[0][..3],
            [0.0, -1.0, 1.0]
        );
        // A translation keeps X in the low 10, then Y, then Z in 11.
        let key = 2046 << 21 | 1023 << 10;
        assert_eq!(
            translation(packed(7, None, &[key])).values,
            [[-1.0, 0.0, 1.0]]
        );
    }

    #[test]
    fn packed_keys_with_ranges_are_scaled() {
        // X from 10 over a range of 4, Z from -2 over a range of 8; Y is
        // not stored.
        let ranges = [(10.0, 4.0), (-2.0, 8.0)];
        let key = 2046 << 21 | 1023 << 10 | 1022;
        let keys = translation(packed(5, Some(&ranges), &[key]));
        assert_eq!(keys.values, [[14.0, 0.0, 6.0]]);
    }

    #[test]
    fn frames_after_the_keys_are_read() {
        // Three parts of one key leave the run 16 bytes long; one part
        // leaves it 8 or 12, and the frames start on the next four.
        for (flags, key_count) in [(7, 3), (1, 3), (1, 2)] {
            let keys = vec![[1.0; 3]; key_count];
            let frames: Vec<u16> = [0, 4, 10].into_iter().take(key_count).collect();
            let run = timed(floats(flags, &keys), 0, &frames, false);
            let got = translation(run);
            let want: Vec<f32> = frames.iter().map(|f| f32::from(*f)).collect();
            assert_eq!(got.frames, want, "{flags} {key_count}");
        }
    }

    #[test]
    fn frames_are_sixteen_bits_past_255_of_them() {
        let run = timed(floats(1, &[[1.0; 3]; 2]), 0, &[0, 299], true);
        let a = read(300, &[(0, Some(run), None)]).unwrap();
        let keys = a.tracks[0].translation.clone().unwrap();
        assert_eq!(keys.frames, [0.0, 299.0]);
    }

    #[test]
    fn one_key_needs_no_frames() {
        // The flag is set, but a lone key is at the start.
        let mut run = floats(7, &[[1.0; 3]]);
        run[3] |= 0x08;
        assert_eq!(translation(run).frames, [0.0]);
    }

    #[test]
    fn keys_packed_another_way_are_not_handled() {
        for packing in [0, 1, 3, 255] {
            let data = animation(&Spec {
                frames: 11,
                seconds: 1.0,
                packing,
                tracks: &[(0, Some(identity()), None)],
            });
            assert!(
                matches!(
                    Animation::parse(&names(), &data),
                    Err(PakError::Unsupported(_))
                ),
                "{packing}"
            );
        }
        for format in [0, 5, 7, 15] {
            let run = header(format, 7, 1);
            assert!(read(11, &[(0, Some(run), None)]).is_err(), "{format}");
        }
    }

    #[test]
    fn keys_past_the_end_are_refused() {
        // More keys than there are bytes for, no keys, and an offset
        // past the end.
        let mut many = floats(7, &[[1.0; 3]]);
        many[..3].copy_from_slice(&[0xFF, 0xFF, 0xFF]);
        assert!(read(11, &[(0, Some(many), None)]).is_err());
        assert!(read(11, &[(0, Some(header(1, 7, 0)), None)]).is_err());
        let data = animation(&Spec {
            frames: 11,
            seconds: 1.0,
            packing: 2,
            tracks: &[(0, Some(identity()), None)],
        });
        let at = data.windows(4).rposition(|w| w == identity()).unwrap();
        // The offsets sit 12 bytes in front of the keys: two and a scale.
        for bad in [4i32, 1, i32::MAX, -2] {
            let mut data = data.clone();
            data[at - 12..at - 8].copy_from_slice(&bad.to_le_bytes());
            let got = Animation::parse(&names(), &data);
            // An offset below zero is a track that says nothing.
            match bad {
                -2 => assert_eq!(got.unwrap().tracks[0].translation, None),
                _ => assert!(got.is_err(), "{bad}"),
            }
        }
    }

    #[test]
    fn a_frame_count_below_one_is_refused() {
        for frames in [0, -1, i32::MIN] {
            assert!(
                read(frames, &[(0, Some(identity()), None)]).is_err(),
                "{frames}"
            );
        }
    }

    #[test]
    fn a_bone_below_zero_is_refused() {
        assert!(read(11, &[(-1, None, None)]).is_err());
    }

    fn whole() -> Vec<u8> {
        animation(&Spec {
            frames: 300,
            seconds: 1.5,
            packing: 2,
            tracks: &[
                (0, Some(floats(7, &[[1.0, 2.0, 3.0]; 2])), Some(identity())),
                (
                    1,
                    Some(timed(shorts(5, &[[1, 2, 3]; 3]), 28, &[0, 1, 299], true)),
                    Some(packed(7, Some(&[(0.0, 1.0); 3]), &[7, 8])),
                ),
                (2, None, Some(packed(3, None, &[9]))),
            ],
        })
    }

    #[test]
    fn the_whole_fixture_reads() {
        let a = Animation::parse(&names(), &whole()).unwrap();
        assert_eq!(a.tracks.len(), 3);
        assert_eq!(
            a.tracks[1].translation.as_ref().unwrap().frames,
            [0.0, 1.0, 299.0]
        );
    }

    #[test]
    fn data_cut_short_is_refused() {
        let data = whole();
        for len in 0..data.len() {
            assert!(Animation::parse(&names(), &data[..len]).is_err(), "{len}");
        }
    }

    #[test]
    fn no_changed_byte_makes_it_panic() {
        let whole = whole();
        for i in 0..whole.len() {
            for flip in [0x01, 0x80, 0xFF] {
                let mut data = whole.clone();
                data[i] ^= flip;
                if let Ok(a) = Animation::parse(&names(), &data) {
                    for t in &a.tracks {
                        if let Some(k) = &t.translation {
                            assert_eq!(k.frames.len(), k.values.len());
                        }
                        if let Some(k) = &t.rotation {
                            assert_eq!(k.frames.len(), k.values.len());
                        }
                    }
                }
            }
        }
    }

    /// Reads animations of the install the folder `UNREAL_INSTALL` names:
    /// one in every `UNREAL_ANIMATION_STEP` (default 50) of the packages
    /// under a folder named `Animations`, and tallies how they come out.
    /// Does nothing when the folder is not set.
    #[test]
    fn real_animations_are_read() {
        use crate::{Install, Package};
        use std::collections::BTreeMap;
        let Some(root) = std::env::var_os("UNREAL_INSTALL") else {
            return;
        };
        let install = Install::open(std::path::Path::new(&root)).unwrap();
        let step = std::env::var("UNREAL_ANIMATION_STEP")
            .ok()
            .and_then(|s| s.parse().ok())
            .unwrap_or(50);
        let mut outcomes: BTreeMap<String, (usize, String)> = BTreeMap::new();
        let (mut tracks, mut keys) = (0usize, 0usize);
        let files = install.files();
        let candidates = files
            .iter()
            .filter(|f| f.file.path.contains("/Animations/") && f.file.path.ends_with(".uasset"));
        for f in candidates.step_by(step) {
            let read = || -> Result<Option<Animation>, PakError> {
                let gone = || PakError::Malformed("a file is missing".into());
                let header = install.read_path(&f.file.path).ok_or_else(gone)??;
                let package = Package::parse(&header)?;
                let Some(export) = package
                    .exports
                    .iter()
                    .find(|e| package.class_of(e) == Some("AnimSequence"))
                else {
                    return Ok(None);
                };
                let second = install
                    .read_path(&f.file.path.replace(".uasset", ".uexp"))
                    .ok_or_else(gone)??;
                Animation::parse(&package.names, package.data(export, &second)?).map(Some)
            };
            let outcome = match read() {
                Ok(Some(a)) => {
                    assert!(a.seconds > 0.0, "{}", f.file.path);
                    for t in &a.tracks {
                        tracks += 1;
                        if let Some(r) = &t.rotation {
                            keys += r.values.len();
                            for q in &r.values {
                                let len = q.iter().map(|x| x * x).sum::<f32>().sqrt();
                                assert!((0.99..1.01).contains(&len), "{}: {q:?}", f.file.path);
                            }
                            assert!(r.frames.windows(2).all(|w| w[0] <= w[1]), "{}", f.file.path);
                            assert!(
                                r.frames.iter().all(|x| *x < a.frames as f32),
                                "{}",
                                f.file.path
                            );
                        }
                    }
                    "read".to_string()
                }
                Ok(None) => "not an animation".to_string(),
                Err(e) => e.to_string(),
            };
            let slot = outcomes.entry(outcome).or_insert((0, f.file.path.clone()));
            slot.0 += 1;
        }
        println!("{tracks} tracks, {keys} rotation keys");
        for (outcome, (n, first)) in &outcomes {
            println!("{n:6}  {outcome}  (first: {first})");
        }
    }
}
