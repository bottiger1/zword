# dwarf_same_names

`same.so` (x86-64 ELF with DWARF) is built by `build.sh` from four units
with g++ 13.3 (C++17, -O2 -g). The build is reproducible: SHA-256
`ea36544b4662b1d7bd4658845161cdabf2463aa4c9df1b3f25beec2fb106754e`.

GCC's debug information names both `Pick<64>` (an int argument, 0x18
bytes) and `Pick<64u>` (unsigned, 0x28 bytes) `Pick<64>`. The units are,
in order:

| Unit | Pick definitions | Functions |
|---|---|---|
| `unsigned.cpp` | `Pick<64u>` | `first` (0x1120), `Pick<64u>` methods |
| `int.cpp` | `Pick<64>` | `second` (0x1160), `solo_sum`, `Pick<64>` methods |
| `both.cpp` | `Pick<64>`, `Pick<64u>` | `both_int` (0x11b0), `both_unsigned` (0x11c0) |
| `declared.cpp` | none (declarations) | `declared` (0x11d0), `solo` (0x11e0), `hold` (0x1200) |

The unsigned type is read first and stored as `Pick<64>`; the int one is
stored as `Pick<64>#2`. `declared` and `Holder::pick` name `Pick<64>`
only by a declaration, so which type they mean is not known. `Solo` is
declared in `declared.cpp` and defined once, in `int.cpp`.
