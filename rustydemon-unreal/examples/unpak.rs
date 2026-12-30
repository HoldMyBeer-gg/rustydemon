//! List a pak, or write one of its files out.
//!
//!   unpak <pak>                    every file with its size
//!   unpak <pak> <path> <out file>  the file at that path, written to <out file>
//!
//! A key for a game whose key is not built in goes in the PAK_KEY
//! environment variable, as 64 hex digits.

use std::{env, error::Error, fs};

use rustydemon_unreal::{Key, Pak};

fn main() -> Result<(), Box<dyn Error>> {
    let args: Vec<String> = env::args().skip(1).collect();
    let key = env::var("PAK_KEY")
        .ok()
        .map(|k| Key::from_hex(&k))
        .transpose()?;
    match args.as_slice() {
        [pak] => {
            for file in Pak::open(pak, key)?.files() {
                println!("{:>12}  {}", file.entry.size, file.path);
            }
        }
        [pak, path, out] => {
            let mut pak = Pak::open(pak, key)?;
            let entry = pak
                .files()
                .iter()
                .find(|f| f.path == *path)
                .map(|f| f.entry.clone())
                .ok_or_else(|| format!("{path} is not in the pak"))?;
            let bytes = pak.read(&entry)?;
            fs::write(out, &bytes)?;
            println!("{} bytes written to {out}", bytes.len());
        }
        _ => return Err("usage: unpak <pak> [<path> <out file>]".into()),
    }
    Ok(())
}
