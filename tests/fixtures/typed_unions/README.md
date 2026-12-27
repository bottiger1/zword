# typed_unions

`unions.cpp` built by `build.sh`: `unions.dll` with `unions.pdb` by MSVC 14.50 (cl.exe 19.50.35741, x64,
`/O2`) under Wine with msvc-wine, without the C runtime, and `unions.so` by g++ 13.3.0 (`-O2`) with its
DWARF. Synthetic names only; neither is ever run. SHA-256:

| File | SHA-256 |
|---|---|
| `unions.dll` | `54d417e17604f285da57c44fe73141cb5751167858954ae4aa6bedbcb4c159fd` |
| `unions.pdb` | `b5a96529d5c9f6b06d28f16cf18f0e33bc2b6b3ae203f2a08f667108f499c5b4` |
| `unions.so` | `58d6887e5e7814c3d0ab9d37ebb98ec190e39c323e935565ca619e1da8a965a5` |

Constants given to members of unions, named, nested and without a name, beside members of none; enumerators
with the names of other things (`i`, `count`, `next`).
Read by the test `a_constant_keeps_its_bytes_in_const_volatile_and_union_members`.
