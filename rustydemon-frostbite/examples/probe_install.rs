//! Open an install and say what it holds.
//!
//! ```text
//! cargo run --release -p rustydemon-frostbite --example probe_install -- <game folder> [name filter]
//! ```

use std::time::Instant;

use rustydemon_frostbite::Archive;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args().skip(1);
    let root = args.next().ok_or("give the game folder")?;
    let filter = args.next();
    let started = Instant::now();
    let archive = Archive::open(&root)?;
    println!(
        "opened in {:.1} s: {} ebx, {} res, {} chunks",
        started.elapsed().as_secs_f32(),
        archive.ebx_count(),
        archive.res_count(),
        archive.chunk_count()
    );
    if let Some(filter) = filter {
        let mut hits: Vec<_> = archive
            .res_names()
            .filter(|(name, _)| name.contains(&filter))
            .collect();
        hits.sort();
        for (name, res_type) in hits {
            let bytes = archive.read_res(name, res_type)?;
            println!("{name}  type 0x{res_type:08x}  {} bytes", bytes.len());
        }
    }
    Ok(())
}
