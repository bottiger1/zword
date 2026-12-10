# symbol_void

`box.so`, `box_nolibc.so` and `box_noplt.so` (x86-64 ELF shared objects) are
built by `build.sh` from `box.cpp` with zig 0.17.1 (`zig cc -x c++ -O2
-fvisibility=hidden -fno-exceptions -fno-rtti`, symbols kept). `box.so` is
linked against the C library and lists `libc.so.6` as needed;
`box_nolibc.so` is the same code linked against nothing; `box_noplt.so` is
`box.so` built with `-fno-plt`, so it calls its imports through the GOT. They
are never run.

| Function | `box.so`, `box_noplt.so` | `box_nolibc.so` | Code |
|---|---|---|---|
| `note(long)` | 0x1620 | 0x15e0 | returns a value |
| `Box::Box(long)` (C1 = C2) | 0x1640 | 0x1600 | exported; ends with a call of `note` |
| `Box::~Box()` (D1 = D2) | 0x1660 | 0x1620 | ends with a call of `note` |
| `Box::~Box()` (D0) | 0x1680 | 0x1640 | tail-calls `operator delete` |
| `relay` | 0x16b0 | 0x1670 | tail-calls `keep<long>` |
| `entry` | 0x16c0 | 0x1680 | exported |
| `drop` | 0x1720 | 0x16e0 | exported; tail-calls `operator delete`, an import |
| `span` | 0x1740 | 0x1700 | exported; tail-calls `strlen`, an import |
| `void keep<long>(long*, long)` | 0x1760 | 0x1720 | its symbol encodes the `void` result; ends with a call of `note` |

Every function but `note`, `entry` and `span` returns nothing, while each
leaves a value in RAX. The symbols of `keep<long>` and `operator delete` say
so in any image. Constructors and destructors return nothing under the
generic Itanium C++ ABI that glibc systems use on x86-64, but return `this`
under other variants (ARM, Fuchsia), so only the images that need
`libc.so.6` show them `void` from their symbols.
