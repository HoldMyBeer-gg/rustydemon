//! Makes Kraken test pairs by calling a closed Oodle library the user supplies.
//! See README.md.

use sha2::{Digest, Sha256};
use std::ffi::c_void;
use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};
use std::ptr;

type CompressFn = unsafe extern "C" fn(
    i32,
    *const u8,
    isize,
    *mut u8,
    i32,
    *const c_void,
    *const c_void,
    *const c_void,
    *mut c_void,
    isize,
) -> isize;

type DecompressFn = unsafe extern "C" fn(
    *const u8,
    isize,
    *mut u8,
    isize,
    i32,
    i32,
    i32,
    *mut u8,
    isize,
    *const c_void,
    *const c_void,
    *mut c_void,
    isize,
    i32,
) -> isize;

const KRAKEN: i32 = 8;
const LEVELS: std::ops::RangeInclusive<i32> = -4..=9;

struct Oodle {
    _lib: libloading::Library,
    compress: CompressFn,
    decompress: DecompressFn,
}

impl Oodle {
    fn load(path: &str) -> Oodle {
        unsafe {
            let lib = libloading::Library::new(path).expect("load dll");
            let compress = *lib
                .get::<CompressFn>(b"OodleLZ_Compress\0")
                .expect("OodleLZ_Compress");
            let decompress = *lib
                .get::<DecompressFn>(b"OodleLZ_Decompress\0")
                .expect("OodleLZ_Decompress");
            Oodle {
                _lib: lib,
                compress,
                decompress,
            }
        }
    }

    fn pack(&self, raw: &[u8], level: i32) -> Result<Vec<u8>, isize> {
        let cap = raw.len() + raw.len() / 4 + 65536;
        let mut out = vec![0u8; cap];
        // Some DLL versions read a little past the end of the input.
        let mut padded = Vec::with_capacity(raw.len() + 4096);
        padded.extend_from_slice(raw);
        padded.resize(raw.len() + 4096, 0);
        let n = unsafe {
            (self.compress)(
                KRAKEN,
                padded.as_ptr(),
                raw.len() as isize,
                out.as_mut_ptr(),
                level,
                ptr::null(),
                ptr::null(),
                ptr::null(),
                ptr::null_mut(),
                0,
            )
        };
        if n < 0 || n as usize > cap {
            return Err(n);
        }
        out.truncate(n as usize);
        Ok(out)
    }

    fn unpack(&self, comp: &[u8], raw_len: usize) -> Result<Vec<u8>, isize> {
        let mut out = vec![0u8; raw_len + 64];
        let n = unsafe {
            (self.decompress)(
                comp.as_ptr(),
                comp.len() as isize,
                out.as_mut_ptr(),
                raw_len as isize,
                1,
                0,
                0,
                ptr::null_mut(),
                0,
                ptr::null(),
                ptr::null(),
                ptr::null_mut(),
                0,
                3,
            )
        };
        if n != raw_len as isize {
            return Err(n);
        }
        out.truncate(raw_len);
        Ok(out)
    }
}

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }
    fn below(&mut self, n: u64) -> u64 {
        (self.next() >> 11) % n
    }
    fn bytes(&mut self, n: usize) -> Vec<u8> {
        (0..n).map(|_| (self.next() >> 24) as u8).collect()
    }
}

const WORDS: &[&str] = &[
    "the", "of", "and", "a", "to", "in", "is", "that", "it", "was", "for", "on", "are", "as",
    "with", "they", "be", "at", "one", "have", "this", "from", "or", "had", "by", "word", "but",
    "what", "some", "we", "can", "out", "other", "were", "all", "there", "when", "up", "use",
    "your", "how", "said", "an", "each", "she", "which", "do", "their", "time", "if", "will",
    "way", "about", "many", "then", "them", "write", "would", "like", "so", "these", "her", "long",
    "make", "thing", "see", "him", "two", "has", "look", "more", "day", "could", "go", "come",
    "did", "number", "sound", "no", "most", "people", "my", "over", "know", "water", "than",
    "call", "first", "who", "may", "down", "side", "been", "now", "find", "archive", "lantern",
    "crab", "shell", "harbour", "window", "texture", "mountain", "quiet",
];

fn text(seed: u64, n: usize) -> Vec<u8> {
    let mut r = Rng(seed);
    let mut s = String::new();
    let mut start = true;
    while s.len() < n {
        let w = WORDS[r.below(WORDS.len() as u64) as usize];
        if start {
            let mut c = w.chars();
            if let Some(f) = c.next() {
                s.push(f.to_ascii_uppercase());
                s.push_str(c.as_str());
            }
            start = false;
        } else {
            s.push_str(w);
        }
        match r.below(40) {
            0 => {
                s.push_str(".\n\n");
                start = true;
            }
            1..=3 => {
                s.push_str(". ");
                start = true;
            }
            4..=6 => s.push_str(", "),
            7 => {
                let _ = write!(s, " {} ", r.below(100000));
            }
            _ => s.push(' '),
        }
    }
    let mut v = s.into_bytes();
    v.truncate(n);
    v
}

fn skewed(seed: u64, n: usize, alphabet: u64) -> Vec<u8> {
    let mut r = Rng(seed);
    (0..n)
        .map(|_| {
            let a = r.below(alphabet);
            let b = r.below(alphabet);
            let c = r.below(alphabet);
            (a.min(b).min(c) * 7 + 3) as u8
        })
        .collect()
}

fn ramp(seed: u64, n: usize) -> Vec<u8> {
    let mut r = Rng(seed);
    let mut v = Vec::with_capacity(n);
    let mut x = 128i32;
    for _ in 0..n {
        x += r.below(5) as i32 - 2;
        v.push(x as u8);
    }
    v
}

fn records(seed: u64, n: usize) -> Vec<u8> {
    let mut r = Rng(seed);
    let mut v = Vec::with_capacity(n + 16);
    let mut i = 0u32;
    while v.len() < n {
        v.extend_from_slice(&i.to_le_bytes());
        v.extend_from_slice(&(i.wrapping_mul(3) as u16).to_le_bytes());
        v.extend_from_slice(&(1.0f32 + (i % 97) as f32 * 0.25).to_le_bytes());
        v.push(r.below(4) as u8);
        v.push(0);
        i += 1;
    }
    v.truncate(n);
    v
}

fn repeat(unit: &[u8], n: usize) -> Vec<u8> {
    unit.iter().copied().cycle().take(n).collect()
}

fn inputs() -> Vec<(String, Vec<u8>)> {
    let mut v: Vec<(String, Vec<u8>)> = Vec::new();
    let mut add = |name: &str, data: Vec<u8>| v.push((name.to_string(), data));

    add("empty", Vec::new());
    add("one_byte", vec![0x41]);
    add("two_bytes", vec![0x41, 0x42]);
    for n in [3usize, 4, 7, 8, 15, 16, 31, 32, 63, 64, 100, 255, 256, 257] {
        add(&format!("text_{n}"), text(11, n));
    }
    for n in [
        1usize,
        2,
        16,
        4096,
        0x1FFFF,
        0x20000,
        0x20001,
        0x3FFFF,
        0x40000,
        0x40001,
        1 << 20,
    ] {
        add(&format!("zeros_{n}"), vec![0u8; n]);
    }
    add("ff_70000", vec![0xFFu8; 70000]);
    for n in [16usize, 1000, 65536, 300000] {
        add(&format!("random_{n}"), Rng(0x9E3779B97F4A7C15).bytes(n));
    }
    for n in [
        1000usize, 5000, 70000, 0x1FFFF, 0x20000, 0x20001, 0x3FFFF, 0x40000, 0x40001, 600000,
    ] {
        add(&format!("text_{n}"), text(22, n));
    }
    add("rep_abc_100", repeat(b"abc", 100));
    add("rep_abc_300000", repeat(b"abc", 300000));
    add("rep_period2_5000", repeat(&[0x10, 0xEF], 5000));
    add("rep_period1000_500000", repeat(&Rng(5).bytes(1000), 500000));
    add(
        "rep_period70000_600000",
        repeat(&Rng(6).bytes(70000), 600000),
    );
    for (alpha, n) in [(2u64, 50000usize), (4, 50000), (16, 200000), (36, 400000)] {
        add(
            &format!("skewed_a{alpha}_{n}"),
            skewed(alpha + 100, n, alpha),
        );
    }
    add("ramp_300000", ramp(77, 300000));
    add("records_400000", records(88, 400000));

    let mut mixed = Vec::new();
    let mut r = Rng(1234);
    while mixed.len() < 1_500_000 {
        let n = 500 + r.below(60000) as usize;
        match r.below(6) {
            0 => mixed.extend(Rng(r.next() | 1).bytes(n)),
            1 => mixed.extend(vec![r.below(256) as u8; n]),
            2 => mixed.extend(text(r.next() | 1, n)),
            3 => mixed.extend(records(r.next() | 1, n)),
            4 => mixed.extend(ramp(r.next() | 1, n)),
            _ => {
                let from = r.below(mixed.len().max(1) as u64) as usize;
                let take = n.min(mixed.len() - from);
                let copy = mixed[from..from + take].to_vec();
                mixed.extend(copy);
            }
        }
    }
    mixed.truncate(1_500_000);
    add("mixed_1500000", mixed);

    // Small inputs, each aimed at one part of the format.
    for n in [3000usize, 12000, 40000] {
        add(&format!("s_text_{n}"), text(301, n));
        add(&format!("s_ramp_{n}"), ramp(302, n));
        add(&format!("s_records_{n}"), records(303, n));
        for alpha in [2u64, 3, 5, 9, 16, 36] {
            add(
                &format!("s_skewed_a{alpha}_{n}"),
                skewed(310 + alpha, n, alpha),
            );
        }
        // Long runs of one byte broken by a few others.
        let mut r = Rng(320 + n as u64);
        let mut runs = Vec::new();
        while runs.len() < n {
            let byte = [0u8, 0, 0, 0xff, 0x20, 0x41][r.below(6) as usize];
            let len = 1 + r.below(400) as usize;
            runs.extend(std::iter::repeat_n(byte, len));
            if r.below(3) == 0 {
                runs.extend(text(r.next() | 1, 1 + r.below(12) as usize));
            }
        }
        runs.truncate(n);
        add(&format!("s_runs_{n}"), runs);
        // Short stretches of every kind, some repeated from earlier.
        let mut r = Rng(330 + n as u64);
        let mut patch = Vec::new();
        while patch.len() < n {
            let len = 20 + r.below(1500) as usize;
            match r.below(7) {
                0 => patch.extend(Rng(r.next() | 1).bytes(len / 4)),
                1 => patch.extend(vec![r.below(256) as u8; len]),
                2 => patch.extend(text(r.next() | 1, len)),
                3 => patch.extend(records(r.next() | 1, len)),
                4 => patch.extend(ramp(r.next() | 1, len)),
                5 => patch.extend(skewed(r.next() | 1, len, 2 + r.below(6))),
                _ => {
                    let from = r.below(patch.len().max(1) as u64) as usize;
                    let take = len.min(patch.len() - from);
                    let copy = patch[from..from + take].to_vec();
                    patch.extend(copy);
                }
            }
        }
        patch.truncate(n);
        add(&format!("s_patchwork_{n}"), patch);
        // A period longer than a short match, repeated.
        add(
            &format!("s_period_{n}"),
            repeat(&Rng(340).bytes(n / 7 + 3), n),
        );
        // Text with a column that counts: a field per line.
        let mut table = String::new();
        let mut i = 0u32;
        while table.len() < n {
            let _ = writeln!(
                table,
                "{:06},{},{:.3},{}",
                i,
                WORDS[(i as usize * 7) % WORDS.len()],
                i as f32 * 0.125,
                i % 9
            );
            i += 1;
        }
        let mut table = table.into_bytes();
        table.truncate(n);
        add(&format!("s_table_{n}"), table);
    }

    let block = Rng(4242).bytes(200_000);
    let mut far = block.clone();
    far.extend(text(33, 700_000));
    far.extend_from_slice(&block);
    far.extend(records(44, 300_000));
    far.extend_from_slice(&block[50_000..150_000]);
    far.extend(text(55, 400_000));
    add("far_matches_1900000", far);

    v
}

fn sha(b: &[u8]) -> String {
    let d = Sha256::digest(b);
    d.iter().fold(String::new(), |mut s, x| {
        let _ = write!(s, "{x:02x}");
        s
    })
}

fn level_tag(l: i32) -> String {
    if l < 0 {
        format!("m{}", -l)
    } else {
        l.to_string()
    }
}

fn head(b: &[u8]) -> String {
    let h: Vec<String> = b.iter().take(4).map(|x| format!("{x:02X}")).collect();
    if h.is_empty() {
        "-".into()
    } else {
        h.join(" ")
    }
}

fn make(dll: &str, tag: &str, out: &Path) {
    let oodle = Oodle::load(dll);
    let raw_dir = out.join("raw");
    let tag_dir = out.join(tag);
    fs::create_dir_all(&raw_dir).unwrap();
    fs::create_dir_all(&tag_dir).unwrap();
    let mut manifest =
        String::from("name\tlevel\traw_len\tcomp_len\traw_sha256\tcomp_sha256\thead\tround_trip\n");
    let (mut ok, mut bad) = (0u32, 0u32);
    for (name, raw) in inputs() {
        let raw_path = raw_dir.join(format!("{name}.bin"));
        match fs::read(&raw_path) {
            Ok(old) => assert!(old == raw, "raw input {name} differs from the one on disk"),
            Err(_) => fs::write(&raw_path, &raw).unwrap(),
        }
        let raw_sha = sha(&raw);
        for level in LEVELS {
            let lt = level_tag(level);
            // Compress in a child process: one DLL version crashes on a few inputs.
            let tmp = tag_dir.join("pack.tmp");
            let _ = fs::remove_file(&tmp);
            let status = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["pack", dll])
                .arg(&raw_path)
                .arg(level.to_string())
                .arg(&tmp)
                .stderr(std::process::Stdio::null())
                .status()
                .unwrap();
            let packed = if status.success() {
                fs::read(&tmp).map_err(|_| -1isize)
            } else {
                Err(status.code().unwrap_or(-999) as isize)
            };
            let _ = fs::remove_file(&tmp);
            match packed {
                Ok(comp) => {
                    let rt = match oodle.unpack(&comp, raw.len()) {
                        Ok(back) if back == raw => "ok".to_string(),
                        Ok(_) => "MISMATCH".to_string(),
                        Err(n) => format!("DECODE_FAILED({n})"),
                    };
                    if rt == "ok" {
                        ok += 1;
                        fs::write(tag_dir.join(format!("{name}.L{lt}.kraken")), &comp).unwrap();
                    } else {
                        bad += 1;
                    }
                    let _ = writeln!(
                        manifest,
                        "{name}\t{level}\t{}\t{}\t{raw_sha}\t{}\t{}\t{rt}",
                        raw.len(),
                        comp.len(),
                        sha(&comp),
                        head(&comp)
                    );
                }
                Err(n) => {
                    bad += 1;
                    let _ = writeln!(
                        manifest,
                        "{name}\t{level}\t{}\t-\t{raw_sha}\t-\t-\tCOMPRESS_FAILED({n})",
                        raw.len()
                    );
                }
            }
        }
    }
    fs::write(tag_dir.join("manifest.tsv"), manifest).unwrap();
    println!("{tag}: {ok} pairs written, {bad} not written (see manifest)");
}

fn check(dll: &str, out: &Path) {
    let oodle = Oodle::load(dll);
    let (mut ok, mut bad) = (0u32, 0u32);
    let mut dirs: Vec<PathBuf> = fs::read_dir(out)
        .unwrap()
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.is_dir() && p.file_name().is_some_and(|n| n != "raw"))
        .collect();
    dirs.sort();
    for dir in dirs {
        let mut files: Vec<PathBuf> = fs::read_dir(&dir)
            .unwrap()
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| p.extension().is_some_and(|x| x == "kraken"))
            .collect();
        files.sort();
        for f in files {
            let stem = f.file_stem().unwrap().to_string_lossy().to_string();
            let name = stem.rsplit_once(".L").unwrap().0;
            let raw = fs::read(out.join("raw").join(format!("{name}.bin"))).unwrap();
            let comp = fs::read(&f).unwrap();
            match oodle.unpack(&comp, raw.len()) {
                Ok(back) if back == raw => ok += 1,
                Ok(_) => {
                    bad += 1;
                    println!("MISMATCH {}", f.display());
                }
                Err(n) => {
                    bad += 1;
                    println!("FAILED({n}) {}", f.display());
                }
            }
        }
    }
    println!("check: {ok} ok, {bad} bad");
}

fn main() {
    let a: Vec<String> = std::env::args().collect();
    match a.get(1).map(String::as_str) {
        Some("make") if a.len() == 5 => make(&a[2], &a[3], Path::new(&a[4])),
        Some("check") if a.len() == 4 => check(&a[2], Path::new(&a[3])),
        Some("unpack") if a.len() == 6 => {
            let comp = fs::read(&a[3]).unwrap();
            let n: usize = a[4].parse().unwrap();
            match Oodle::load(&a[2]).unpack(&comp, n) {
                Ok(raw) => fs::write(&a[5], raw).unwrap(),
                Err(e) => {
                    eprintln!("decode failed: {e}");
                    std::process::exit(1);
                }
            }
        }
        Some("pack") if a.len() == 6 => {
            let raw = fs::read(&a[3]).unwrap();
            let level: i32 = a[4].parse().unwrap();
            match Oodle::load(&a[2]).pack(&raw, level) {
                Ok(comp) => fs::write(&a[5], comp).unwrap(),
                Err(e) => {
                    eprintln!("compress failed: {e}");
                    std::process::exit(1);
                }
            }
        }
        _ => {
            eprintln!("usage: see README.md");
            std::process::exit(2);
        }
    }
}
