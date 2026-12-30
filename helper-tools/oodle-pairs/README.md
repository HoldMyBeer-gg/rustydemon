# oodle-pairs

Makes the answers `rustydemon-oodle` is tested against: inputs of many
kinds, and what a closed Oodle library compresses each of them to with
Kraken at every level.

It needs an Oodle library of your own. Many games ship one beside their
executable as `oo2core_<n>_win64.dll`. The project does not ship one and
this tool does not look for one: you give it the path. It loads the
library and calls its `OodleLZ_Compress` and `OodleLZ_Decompress`, so it
runs where that library does.

```bash
cargo run --release -- make  <library> <set> <folder>
cargo run --release -- check <library> <folder>
cargo run --release -- pack   <library> <raw file> <level> <packed file>
cargo run --release -- unpack <library> <packed file> <unpacked length> <raw file>
```

`make` writes each input to `<folder>/raw/<name>.bin` and its packed
forms to `<folder>/<set>/<name>.L<level>.kraken`, levels -4 to 9 (`m4`
in a name is -4). It unpacks each with the same library before keeping
it, and lists them all in `<folder>/<set>/manifest.tsv`. The inputs are
made from fixed seeds, so they are the same on every run. Run it once
for each library you have, with a set name for each, into one folder.

`check` unpacks every pair in the folder with one library and compares.
A newer library reads what an older one wrote; the other way round does
not always hold.

Each input is compressed in a process of its own, because some versions
of the library crash on some inputs. Those pairs are left out and the
manifest says so.

To run the decoder over a folder made this way:

```bash
OODLE_KRAKEN_PAIRS=<folder> cargo test --release -p rustydemon-oodle --test answer_key
```
