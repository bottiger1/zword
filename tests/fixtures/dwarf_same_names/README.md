# dwarf_same_names

`same.so` (x86-64 ELF with DWARF) is built by `build.sh` from five units
with g++ 13.3 (C++17, -O2 -g). The build is reproducible: SHA-256
`f00cc3e5f36dcfa8ee61684895b9c16004a338aa435b5c79dc561cd76c952119`.

GCC's debug information names both `Pick<64>` (an int argument, 0x18
bytes) and `Pick<64u>` (unsigned, 0x28 bytes) `Pick<64>`. The units are,
in order:

| Unit | Pick definitions | Functions |
|---|---|---|
| `unsigned.cpp` | `Pick<64u>` | `first` (0x1120), `Pick<64u>` methods |
| `int.cpp` | `Pick<64>` | `second` (0x1160), `solo_sum`, `Pick<64>` methods |
| `both.cpp` | `Pick<64>`, `Pick<64u>` | `both_int` (0x11b0), `both_unsigned` (0x11c0) |
| `declared.cpp` | none (declarations) | `declared` (0x11d0), `solo` (0x11e0), `hold` (0x1200) |
| `mixed.cpp` | `Pick<64>` (`Pick<64u>` declared) | `mixed` (0x1210) |

The unsigned type is read first and stored as `Pick<64>`; the int one is
stored as `Pick<64>#2`. `declared` and `Holder::pick` name `Pick<64>`
only by a declaration, so which type they mean is not known. `Solo` is
declared in `declared.cpp` and defined once, in `int.cpp`. In `mixed.cpp`,
`Mixed::i` names the unit's own definition (the int type, `Pick<64>#2`),
while `Mixed::u` names `Pick<64u>` by a declaration that GCC also names
`Pick<64>`: which type it means is not known either.
