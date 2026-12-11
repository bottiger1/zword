# class_names

`names.debug` (x86-64 ELF with DWARF) and `names.so` (the same build,
stripped but for its `_ZTV` vtable symbols) are built by `build.sh` from
`names.cpp` with g++ 13.3 (C++17). The build is reproducible: SHA-256
`6db5e27049d924a883866a90edee73ee195e83ab6beda1094768dd7edf5f94b0`
(`names.so`) and
`f006ae6b3f5816bc0c839ea6c8c317fe028be233e6b6b84c4f3de52ad92702a0`
(`names.debug`).

The RTTI names, demangled, and the debug information name the same
classes differently:

| RTTI (demangled) | Debug information |
|---|---|
| `Ring<unsigned int, 64u>` | `Ring<unsigned int, 64>` |
| `Ring<long, 8u>` | `Ring<long int, 8>` |
| `Box<int, 4>` | `Box<int, 4>` |
| `Pick<64u>` (first) | `Pick<64>` |
| `Pick<64>` | `Pick<64>` |

The two `Pick` instances lay out `x` at different offsets (0x20 and
0x10). `Wide`, its derived class `Kid` and `Over` (a union of a `long`,
`short[4]` and `unsigned char[8]` at 0x8, read at 0x8, 0xa and 0xf) are the
classes the tests declare wrong types for.
