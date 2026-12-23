//! Read one asset description and say what it holds.
//!
//! ```text
//! cargo run --release -p rustydemon-frostbite --example ebx_summary -- <game folder> <asset name>
//! ```

use rustydemon_frostbite::{
    ebx::{Ebx, Value},
    Archive,
};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [root, name] = args.as_slice() else {
        return Err("give the game folder and an asset name".into());
    };
    let archive = Archive::open(root)?;
    let ebx = Ebx::parse(&archive.read_ebx(name)?)?;
    println!(
        "{} imports, {} instances",
        ebx.imports.len(),
        ebx.instances.len()
    );
    for instance in ebx.instances.iter().take(8) {
        println!("{}", instance.object.type_name);
        for (field, value) in &instance.object.fields {
            let shown = match value {
                Value::Array(items) => format!("{} items", items.len()),
                Value::Object(o) => format!("a {}", o.type_name),
                other => format!("{other:?}"),
            };
            println!("    {field}: {shown}");
        }
    }
    Ok(())
}
