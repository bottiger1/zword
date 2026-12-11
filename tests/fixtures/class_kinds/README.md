# class_kinds

`kinds.debug` (x86-64 ELF) and `kinds.so` (the same build, stripped but for
its `_ZTV` vtable symbols) are built by `build.sh` with g++ 13.3 (C++17)
from `kinds.cpp`, compiled with debug information, and `kinds_int.cpp`,
compiled without. The build is reproducible in one directory: SHA-256
`bc08ae37bd956c720293b9ce3255c7f9cb9651d2068ce2afc8ca73d45fcb71ac`
(`kinds.so`) and
`f3a843f70416a0c9bcfbb9fa6f16fbebe3fe4b55a285d0dd3bc90e04183fe231`
(`kinds.debug`).

- `U<1l>` (`long arr[3]` at 0x8, `tail` at 0x20) is described by the debug
  information under the name `U<1>`; `U<1>` (`int arr[3]` at 0x8, `tail`
  at 0x14), from the unit without debug information, has no description.
  Both have RTTI.
- `Fl` reads its `float` at 0x8 with a float load.
- `Back` reads the `long` 8 bytes before its start (`this[-1]`), inside
  the `Holder` that places it at 0x8.
