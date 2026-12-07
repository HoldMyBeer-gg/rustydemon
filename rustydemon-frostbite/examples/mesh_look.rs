//! Say which textures a mesh wears.
//!
//! ```text
//! cargo run --release -p rustydemon-frostbite --example mesh_look -- <game folder> <mesh name>...
//! ```

use std::time::Instant;

use rustydemon_frostbite::Archive;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args().skip(1);
    let root = args.next().ok_or("give the game folder, then mesh names")?;
    let archive = Archive::open(&root)?;
    let started = Instant::now();
    archive.index_looks();
    println!("indexed in {:.1} s", started.elapsed().as_secs_f32());
    for name in args {
        let started = Instant::now();
        let look = archive.mesh_look(&name)?;
        println!(
            "{name} ({:.0} ms)",
            started.elapsed().as_secs_f32() * 1000.0
        );
        match look {
            None => println!("    no database dresses it"),
            Some(materials) => {
                for (i, wear) in materials.iter().enumerate() {
                    println!("    material {i}");
                    for (slot, texture) in &wear.textures {
                        println!("        {slot:<20} {texture}");
                    }
                    for (name, v) in &wear.vectors {
                        println!("        {name:<20} {v:?}");
                    }
                }
            }
        }
    }
    Ok(())
}
