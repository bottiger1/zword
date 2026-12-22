# typed_text

`typed.cpp` and `typed.h` built by `build.sh`: `typed.dll` with `typed.pdb` by MSVC 14.50
(cl.exe 19.50.35741, x64, `/O2`) under Wine with msvc-wine, without the C runtime, and `typed.so`
by g++ 13.3.0 (`-O2`, stripped, no debug information; the test states the types of `typed.h` and
the prototypes). Synthetic names only; neither is ever run. SHA-256:

| File | SHA-256 |
|---|---|
| `typed.dll` | `ce1e15c27fb58783b8289642bffbc4fecee5c30f0278dab41d18bd05eb998fba` |
| `typed.pdb` | `3577c1683028488d7d35a590f4c76838f6e3e8c5e44785cc0f590e3f92c39444` |
| `typed.so` | `8cb2ecce19156e12ac748ba23935e39be1f226f8d720bfca2080d74d3afb3cf4` |

Two enumerators of `Mode` have the value 3, no name of `Caps` covers the bit 4, `wide_mode` holds
an enum in an integer field, `slot` is a union, `kind` a bit-field, and `weight_bits`, `mode_byte`
and `clear_pair` read or write members at another type or width than declared.
