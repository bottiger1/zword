# r3fix

Small x86-64 Linux images for the tests of `tests/onecall.rs` and
`src/elf_cold_parts.rs`, built by `build.sh` with Ubuntu clang 20.1.8 and
GCC 11.4 (`g++`, `gcc`). Not reproducible byte for byte across compiler
versions; the tests name addresses in these builds.

| file | source | build | functions |
|---|---|---|---|
| `frame_walk.so` (stripped) | `frame_walk.c`, `frame_walk_up.s` | clang -O1 | wd 0x1100, wdk 0x1140, wu 0x1180: a pointer into a frame array walked down (wd, wdk) and up (wu) in a loop |
