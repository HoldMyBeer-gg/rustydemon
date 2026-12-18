//! Hostile TVFS directories: every table here was made to hurt the walker.
use super::*;

/// Files by encoding key, and nothing else.
struct Blobs(HashMap<Md5Hash, Vec<u8>>);

impl FileOpener for Blobs {
    fn open_by_ekey(&self, ekey: &Md5Hash) -> Result<Vec<u8>, CascError> {
        self.0
            .get(ekey)
            .cloned()
            .ok_or_else(|| CascError::Config("no such blob".into()))
    }
    fn ckey_for_ekey(&self, _ekey: &Md5Hash) -> Option<Md5Hash> {
        None
    }
    fn best_ekey(&self, _ckey: &Md5Hash) -> Option<Md5Hash> {
        None
    }
}

fn key(n: u8) -> Md5Hash {
    Md5Hash::from_bytes([n; 16])
}

/// A TVFS directory with 9-byte encoding keys around the three tables.
fn directory(path: &[u8], vfs: &[u8], cft: &[u8]) -> Vec<u8> {
    let mut out = vec![0u8; 46];
    out[0..4].copy_from_slice(&TVFS_MAGIC.to_le_bytes());
    out[4] = 1;
    out[5] = 46;
    out[6] = 9;
    out[7] = 9;
    let mut at = 46u32;
    for (i, table) in [path, vfs, cft].into_iter().enumerate() {
        let field = 12 + i * 8;
        out[field..field + 4].copy_from_slice(&at.to_be_bytes());
        out[field + 4..field + 8].copy_from_slice(&(table.len() as u32).to_be_bytes());
        at += table.len() as u32;
    }
    for table in [path, vfs, cft] {
        out.extend_from_slice(table);
    }
    out
}

/// A folder node holding `inner`.
fn folder(inner: &[u8]) -> Vec<u8> {
    let mut out = vec![0xFF];
    out.extend_from_slice(&(0x8000_0000 | (inner.len() as u32 + 4)).to_be_bytes());
    out.extend_from_slice(inner);
    out
}

/// A named leaf whose spans start at `vfs_offset` in the span table.
fn leaf(name: &[u8], vfs_offset: u32) -> Vec<u8> {
    let mut out = vec![name.len() as u8];
    out.extend_from_slice(name);
    out.push(0xFF);
    out.extend_from_slice(&vfs_offset.to_be_bytes());
    out
}

/// A span table where span `i` points at CFT entry `i`.
fn spans(count: usize) -> Vec<u8> {
    let mut out = vec![];
    for i in 0..count {
        out.push(1);
        out.extend_from_slice(&[0; 8]);
        out.push((i * 9) as u8);
    }
    out
}

fn cft(keys: &[Md5Hash]) -> Vec<u8> {
    keys.iter().flat_map(|k| k.0[..9].to_vec()).collect()
}

/// Walk `root` on a thread with the app's 2 MiB stack.
fn load(root: Md5Hash, subdirs: Vec<(Md5Hash, Md5Hash)>, blobs: Blobs) -> Result<usize, String> {
    load_capped(root, subdirs, blobs, MAX_FILES)
}

fn load_capped(
    root: Md5Hash,
    subdirs: Vec<(Md5Hash, Md5Hash)>,
    blobs: Blobs,
    max_files: usize,
) -> Result<usize, String> {
    std::thread::Builder::new()
        .stack_size(2 << 20)
        .spawn(move || {
            TvfsRootHandler::load_capped(&root, &subdirs, &blobs, max_files)
                .map(|h| h.file_paths.len())
                .map_err(|e| e.to_string())
        })
        .unwrap()
        .join()
        .unwrap()
}

#[test]
fn an_honest_tree_with_a_sub_directory_lists_every_file() {
    let (root, sub, a, b) = (key(1), key(2), key(3), key(4));
    let mut path = leaf(b"a", 0);
    path.extend(leaf(b"sub", 10));
    let root_dir = directory(&folder(&path), &spans(2), &cft(&[a, sub]));
    let sub_dir = directory(&folder(&leaf(b"b", 0)), &spans(1), &cft(&[b]));
    let blobs = Blobs(HashMap::from([(root, root_dir), (sub, sub_dir)]));
    assert_eq!(load(root, vec![(sub, sub)], blobs), Ok(2));
}

#[test]
fn a_folder_smaller_than_its_own_size_field_is_an_error() {
    let root = key(1);
    let mut path = vec![1, b'a', 0xFF, 0x80, 0, 0, 0];
    path.extend(leaf(b"b", 0));
    let blobs = Blobs(HashMap::from([(
        root,
        directory(&folder(&path), &spans(1), &cft(&[key(3)])),
    )]));
    assert!(load(root, vec![], blobs).is_err());
}

#[test]
fn folders_nested_a_hundred_thousand_deep_are_refused() {
    let root = key(1);
    let mut path = leaf(b"a", 0);
    for _ in 0..100_000 {
        path = folder(&path);
    }
    let blobs = Blobs(HashMap::from([(
        root,
        directory(&path, &spans(1), &cft(&[key(3)])),
    )]));
    assert!(load(root, vec![], blobs).is_err());
}

#[test]
fn a_sub_directory_that_mounts_itself_is_opened_once() {
    let (root, sub, a) = (key(1), key(2), key(3));
    let mut inner = leaf(b"a", 0);
    inner.extend(leaf(b"again", 10));
    let sub_dir = directory(&folder(&inner), &spans(2), &cft(&[a, sub]));
    let root_dir = directory(&folder(&leaf(b"sub", 0)), &spans(1), &cft(&[sub]));
    let blobs = Blobs(HashMap::from([(root, root_dir), (sub, sub_dir)]));
    assert_eq!(load(root, vec![(sub, sub)], blobs), Ok(1));
}

#[test]
fn one_sub_directory_mounted_under_many_names_is_listed_under_each() {
    let (root, sub) = (key(1), key(2));
    // 200 files in the sub-directory, mounted under 200 names.
    let files: Vec<Md5Hash> = (0..200u8)
        .map(|i| Md5Hash::from_bytes([i, 9, 9, 9, 9, 9, 9, 9, 9, 0, 0, 0, 0, 0, 0, 0]))
        .collect();
    // The CFT is over 255 bytes, so each span record is 11 bytes: a count,
    // eight bytes of offset and length, and a two-byte CFT offset.
    let (mut inner, mut vfs) = (vec![], vec![]);
    for i in 0..200usize {
        inner.extend(leaf(format!("f{i}").as_bytes(), (i * 11) as u32));
        vfs.extend_from_slice(&[1, 0, 0, 0, 0, 0, 0, 0, 0]);
        vfs.extend_from_slice(&((i * 9) as u16).to_be_bytes());
    }
    let sub_dir = directory(&folder(&inner), &vfs, &cft(&files));
    let mut outer = vec![];
    for i in 0..200usize {
        outer.extend(leaf(format!("m{i}").as_bytes(), 0));
    }
    let root_dir = directory(&folder(&outer), &spans(1), &cft(&[sub]));
    let blobs = || {
        Blobs(HashMap::from([
            (root, root_dir.clone()),
            (sub, sub_dir.clone()),
        ]))
    };
    // Diablo IV does this with its locale folders, so every name counts.
    assert_eq!(load(root, vec![(sub, sub)], blobs()), Ok(40_000));
    // But not past the cap: a few such folders nested could make billions.
    assert!(load_capped(root, vec![(sub, sub)], blobs(), 39_999).is_err());
}

#[test]
fn a_chain_of_sub_directories_each_mounting_the_next_is_cut_off() {
    let link = |n: u16| {
        let mut b = [0u8; 16];
        b[..2].copy_from_slice(&n.to_be_bytes());
        b[2] = 7;
        Md5Hash::from_bytes(b)
    };
    let mut blobs = HashMap::new();
    let mut subdirs = vec![];
    for n in 0..20_000u16 {
        let dir = directory(&folder(&leaf(b"next", 0)), &spans(1), &cft(&[link(n + 1)]));
        blobs.insert(link(n), dir);
        subdirs.push((link(n + 1), link(n + 1)));
    }
    assert!(load(link(0), subdirs, Blobs(blobs)).is_ok());
}

#[test]
fn empty_sub_directories_that_each_mount_the_next_twice_stop_soon() {
    // Forty levels of two mounts each is 2^40 opens with no file to count.
    let link = |n: u8| Md5Hash::from_bytes([n, 5, 5, 5, 5, 5, 5, 5, 5, 0, 0, 0, 0, 0, 0, 0]);
    let mut blobs = HashMap::new();
    let mut subdirs = vec![];
    for n in 0..40u8 {
        let mut path = leaf(b"x", 0);
        path.extend(leaf(b"y", 0));
        blobs.insert(
            link(n),
            directory(&folder(&path), &spans(1), &cft(&[link(n + 1)])),
        );
        subdirs.push((link(n + 1), link(n + 1)));
    }
    blobs.insert(
        link(40),
        directory(&folder(&leaf(b"end", 0)), &spans(1), &cft(&[key(3)])),
    );
    let began = std::time::Instant::now();
    let _ = load(link(0), subdirs, Blobs(blobs));
    assert!(began.elapsed().as_secs() < 10, "{:?}", began.elapsed());
}
