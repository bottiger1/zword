# elf_cold

`cold.so` is built by `build.sh` from `cold.cpp` and `split.s` with zig
0.17.1 (`zig c++ -target x86_64-linux-gnu -O2`, `-mllvm -mfs-split-ehcode`,
stripped). The build is reproducible.

Rows of its unwind table (`readelf --debug-dump=frames`):

| Range | Function | What it is |
|---|---|---|
| 0x1a50..0x1a8b | `cleaned` | two cleanups, landing pads in its part |
| 0x1a8b..0x1a9a | part of `cleaned` | its FDE starts with `def_cfa rbp+16` |
| 0x1aa0..0x1ac3 | `guarded` | a catch and a cleanup, landing pad in its part |
| 0x1ac3..0x1af6 | part of `guarded` | its FDE starts with `def_cfa rbp+16` |
| 0x1b00..0x1b58 | `unlikely_path` | one cleanup, landing pad in its part |
| 0x1b58..0x1b65 | part of `unlikely_path` | its FDE starts with `def_cfa rbp+16` |
| 0x1bb4..0x1bc5 | `check_range` | jumps into its part (`js rel32`) |
| 0x1bc5..0x1bcf | part of `check_range` | jumps back into the function |

Each function's first call-site table states a length that runs over the
table of its part, which follows it.
