# rustydemon-unreal

Reads the `.pak` archives of Unreal Engine 4 games.

So far it reads the footer at the end of a pak, which says where the index
is, whether it is encrypted and which compression methods the archive
uses. Two layouts are known: the engine's own for 4.26, and the one
Torchlight: Infinite uses, which has its own magic number and one more
byte.

```
use rustydemon_unreal::Footer;

# fn main() -> Result<(), Box<dyn std::error::Error>> {
# let (tail, file_len): (Vec<u8>, u64) = (Vec::new(), 0);
# if false {
let footer = Footer::parse(&tail, file_len)?;
println!("index at {} for {} bytes", footer.index_offset, footer.index_size);
# }
# Ok(())
# }
```
