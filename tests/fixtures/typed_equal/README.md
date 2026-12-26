# typed_equal

`equal.cpp` built by `build.sh`: `equal.dll` with `equal.pdb` by MSVC 14.50 (cl.exe, x64, `/O2`)
under Wine with msvc-wine, without the C runtime, and `equal.so` by g++ 13 (`-O2`, DWARF).
Synthetic names only; neither is ever run. SHA-256:

| File | SHA-256 |
|---|---|
| `equal.dll` | `fc5d21742aa7e8e6619a880bccedf5b2b90b8c18bac0830708bc4e50e4be01ff` |
| `equal.pdb` | `e9bf1c58ac63f156c107db1c9b51270fab82eef14777551b87d05021a757dc3a` |
| `equal.so` | `aaa065f6f3d1b4be20531e78b42c5e697364b7ce78826deececf0e8751a93eb9` |

Places that differ from what an overload refers to in one part of the type: `const` and `volatile` in
every mix, namespaces, nested classes, template arguments, lengths of arrays, enumerations, pointers.
Read by the test `types_that_look_alike_keep_the_cast`.
