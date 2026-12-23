# typed_names

`names.cpp` built by `build.sh`: `names.dll` with `names.pdb` by MSVC 14.50 (cl.exe 19.50.35741, x64,
`/O2`) under Wine with msvc-wine, without the C runtime, and `names.so` by g++ 13.3.0 (`-O2`) with its
DWARF. Synthetic names only; neither is ever run. SHA-256:

| File | SHA-256 |
|---|---|
| `names.dll` | `c69ab54df0833185bb2d42553f790f7cb333238c9fcba63ee6a2bd370d59845c` |
| `names.pdb` | `ee09ca9b4b837028d34401377a3195c5d15af25f6a8dba40af54027e36fa9ef7` |
| `names.so` | `4a592c8fc060c740c052b1bc0d4ee48bea65fdeae8ef9d6abc5d8d6962234431` |

Places whose address alone does not give the name: a destructor in the table of a second base, a table
read before the object changes, members of a base that the class hides, an integer 0 stored from a
floating-point register, and arrays one after the other. Read by the tests in `tests/types.rs` that call
`names_hold`.
