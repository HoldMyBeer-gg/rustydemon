//! Read every asset description and resource in an install and count
//! what will not read: a whole-game check of the readers.
//!
//! ```text
//! cargo run --release -p rustydemon-frostbite --example read_all -- <game folder>
//! ```

use std::time::Instant;

use rustydemon_frostbite::Archive;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let root = std::env::args().nth(1).ok_or("give the game folder")?;
    let started = Instant::now();
    let archive = Archive::open(&root)?;
    println!(
        "opened in {:.1} s: {} ebx, {} res, {} chunks",
        started.elapsed().as_secs_f32(),
        archive.ebx_count(),
        archive.res_count(),
        archive.chunk_count()
    );
    match archive.patch_dir() {
        Some(dir) => println!("patch: {}", dir.display()),
        None => println!("patch: none"),
    }
    let mut failed = 0usize;
    let mut say = |what: &str, name: &str, why: String| {
        failed += 1;
        if failed <= 20 {
            println!("  {what} {name}: {why}");
        }
    };
    let mut names: Vec<&str> = archive.ebx_names().collect();
    names.sort_unstable();
    for name in &names {
        match archive.read_ebx(name) {
            Ok(bytes) if bytes.starts_with(&[0xCE, 0xD1, 0xB2, 0x0F]) => {}
            Ok(bytes) => say("ebx", name, format!("starts {:02x?}", bytes.get(..4))),
            Err(e) => say("ebx", name, e.to_string()),
        }
    }
    let mut res: Vec<(&str, u32)> = archive.res_names().collect();
    res.sort_unstable();
    for (name, res_type) in &res {
        let want = archive.res(name, *res_type).map(|r| r.original_size);
        match archive.read_res(name, *res_type) {
            Ok(bytes) if Some(bytes.len() as u64) == want => {}
            Ok(bytes) => say(
                "res",
                name,
                format!("{} bytes, listed {want:?}", bytes.len()),
            ),
            Err(e) => say("res", name, e.to_string()),
        }
    }
    println!(
        "read {} ebx and {} res in {:.1} s, {failed} would not read",
        names.len(),
        res.len(),
        started.elapsed().as_secs_f32()
    );
    Ok(())
}
