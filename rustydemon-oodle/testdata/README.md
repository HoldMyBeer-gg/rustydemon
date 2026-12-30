# Test pairs

Each `.kraken` file here is one of our own inputs compressed by a closed
Oodle library, and the `.bin` file it names is that input. None of it is
game data: the inputs come from the generator in
`helper-tools/oodle-pairs`, which is seeded and makes the same bytes
every time.

A file is named `<input>.<library>.L<level>.kraken`. The library is the
major version of the `oo2core_*_win64.dll` that made it (`v5` is
`oo2core_5_win64.dll`), and the level is the one given to
`OodleLZ_Compress`, with `m3` for -3.

| File | Unpacks to | Bytes packed | Bytes unpacked |
|------|------------|--------------|----------------|
| `one_byte.v5.L0.kraken` | `one_byte.bin` | 3 | 1 |
| `patchwork_3000.v6.L2.kraken` | `patchwork_3000.bin` | 2389 | 3000 |
| `patchwork_3000.v6.L8.kraken` | `patchwork_3000.bin` | 1900 | 3000 |
| `patchwork_3000.v8.L7.kraken` | `patchwork_3000.bin` | 1882 | 3000 |
| `records_3000.v5.L8.kraken` | `records_3000.bin` | 772 | 3000 |
| `records_3000.v6.L6.kraken` | `records_3000.bin` | 933 | 3000 |
| `records_3000.v6.L7.kraken` | `records_3000.bin` | 855 | 3000 |
| `records_40000.v8.L7.kraken` | `records_40000.bin` | 6345 | 40000 |
| `skewed_a2_12000.v6.L5.kraken` | `skewed_a2_12000.bin` | 846 | 12000 |
| `skewed_a2_3000.v6.L5.kraken` | `skewed_a2_3000.bin` | 235 | 3000 |
| `table_12000.v8.L7.kraken` | `table_12000.bin` | 2664 | 12000 |
| `text_257.v6.L3.kraken` | `text_257.bin` | 188 | 257 |
| `text_257.v8.Lm3.kraken` | `text_257.bin` | 204 | 257 |
| `zeros_4096.v5.L0.kraken` | `zeros_4096.bin` | 6 | 4096 |

They were picked so that between them they reach each part of the format
a small input can: stored and filled blocks, chunks with and without
matches, both ways of keeping literals, both codes for distances, long
lengths, and byte arrays of every kind in each of their forms.

To make them again, build the tool in `helper-tools/oodle-pairs` and
point it at an Oodle library of your own:

```bash
cd helper-tools/oodle-pairs
cargo run --release -- make /path/to/oo2core_9_win64.dll v9 pairs
```

That writes every input to `pairs/raw` and its packed forms to
`pairs/v9`. An input here is the one there named with `s_` in front, or
by the same name. Other versions of the library pack the same input to
other bytes; any of them is a fair test.
