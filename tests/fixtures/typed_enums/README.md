# typed_enums

`enums.cpp` built by `build.sh`: `enums.dll` with `enums.pdb` by MSVC 14.50 (cl.exe, x64, `/O2`)
under Wine with msvc-wine, without the C runtime, and `enums.so` by g++ 13 (`-O2`, DWARF).
Synthetic names only; neither is ever run. SHA-256:

| File | SHA-256 |
|---|---|
| `enums.dll` | `c99942f3345fa0e3f125dc3902bcea2cf2b9b0ba7d7920202b0a36ddc1231985` |
| `enums.pdb` | `78a80e33e0e8aa9a95aa7eb2ef2947a5ba30fe14ab7805b56b8eda8e7cda7662` |
| `enums.so` | `89b27d57c644528ecd2466bf3039afe0fee2a94aa7093038a8cc87833978c4b8` |

Enum members of objects on the stack that are given an enum of their own type, of another type and an
integer, and a union. Read by `tests/typed_enums.rs`.
