# typed_handed

`handed.cpp` built by `build.sh`: `handed.dll` with `handed.pdb` by MSVC 14.50 (cl.exe, x64,
`/O2`) under Wine with msvc-wine, without the C runtime, and `handed.so` by g++ 13 (`-O2`,
DWARF). Synthetic names only; neither is ever run. SHA-256:

| File | SHA-256 |
|---|---|
| `handed.dll` | `352c7eca7c17c78b7b77fa173a28a7640bd93e154077577c26b7271d05c3c40e` |
| `handed.pdb` | `958a93bb03589cd0daab237edf9755858ac8dc7b515c36133a34737196784bd3` |
| `handed.so` | `e78843a86659dc0cb30ad52436c092dd1cb04ab9d8e6a930f9373ecc6ad2c993` |

Functions that jump to another one with their own 8, 20 and 24 arguments, as they came or with the
last one changed. Read by tests in `tests/types.rs`.
