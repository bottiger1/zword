# r3fix

Small x86-64 Linux images for the tests of `tests/onecall.rs` and
`src/elf_cold_parts.rs`, built by `build.sh` with Ubuntu clang 20.1.8 and
GCC 11.4 (`g++`, `gcc`). Not reproducible byte for byte across compiler
versions; the tests name addresses in these builds.

| file | source | build | functions |
|---|---|---|---|
| `frame_walk.so` (stripped) | `frame_walk.c`, `frame_walk_up.s` | clang -O1 | wd 0x1100, wdk 0x1140, wu 0x1180: a pointer into a frame array walked down (wd, wdk) and up (wu) in a loop |
| `layout_chain.so` | `layout_chain.c` | clang -O2 | h 0x1100, g 0x1110, c 0x1120, c2 0x1130, d 0x1150: calls that only the layout ends (a declared function starts after them), through a chain |
| `eh_arms.so` | `eh_arms.cpp` | clang++ -O2 | arms 0x1150, cleanup_only 0x11b0: a try/catch in each arm whose handlers go on in one shared routine |
| `eh_arms_gcc.so` | `eh_arms.cpp` | g++ -O2 | arms 0x1230 and its cold part 0x1100 |
| `over.so` | `over.cpp` | clang++ -O2 | call_weight 0x2190, call_name 0x21a0; no table of Dog in the image |
| `over_gcc.so` | `over.cpp` | g++ -O2 | call_weight 0x2240, call_name 0x2260; every class's table in the image |
| `shared_lsda.so` | `shared_lsda_gen.py 64` | gcc -nostdlib | 64 one-byte functions whose unwind rows name one call-site table of 4,095 rows |
| `eh_result.so` | `eh_result.cpp` | clang++ -O2 | callres 0x1150: each handler's result goes on through the shared `__cxa_end_catch` block into the body |
| `many.so` | `many.cpp` | g++ -O2 | call_f 0x3300: a virtual call that twenty classes override |
| `budget.so` | `budget_gen.py 800` | g++ -O1 | `_Z11call_weightP6Animal`: a virtual call in an image whose reference index takes more than one batch |
| `pdb_rec.dll`, `pdb_rec.pdb` | `pdb_rec.c` | zig cc 0.17.1 -O1 -g -nostdlib, x86_64-windows-gnu | back, fill, mid: a PDB-typed structure pointer used with byte arithmetic and indexes of another width |
