# typed_pointers

`pointers.cpp` built by `build.sh`: `pointers.dll` with `pointers.pdb` by MSVC 14.50 (cl.exe
19.50.35741, x64, `/O2`) under Wine with msvc-wine, without the C runtime, and `pointers.so` by g++
13.3.0 (`-O2`) with its DWARF. Synthetic names only; neither is ever run. SHA-256:

| File | SHA-256 |
|---|---|
| `pointers.dll` | `6ce9182109bcf5618e1da85466416c245397c0d29e10594f21cbe1beab78f329` |
| `pointers.pdb` | `5b62ebffffbbbb97783f09ed1cd2fdb212ac7d8520207a0b45d8b30acc05d5ef` |
| `pointers.so` | `e9940afc9c2d13a75ae967a681a6d389a625dd1f76603c6afbbb09515f0f294c` |

Calls through pointers to functions whose type the debug information gives: a parameter, a global, a
member of a table behind a global, and a local copy. In `either` a union does not say which of two
types it is, and `no_pointer` calls an integer. Read by
`a_call_through_a_typed_pointer_passes_what_its_type_lists` in `tests/types.rs`.
