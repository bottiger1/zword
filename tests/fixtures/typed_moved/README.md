# typed_moved

`moved.cpp` built by `build.sh`: `moved.dll` with `moved.pdb` by MSVC 14.50 (cl.exe, x64, `/O2`)
under Wine with msvc-wine, without the C runtime, and `moved.so` by g++ 13 (`-O2`, DWARF).
Synthetic names only; neither is ever run. SHA-256:

| File | SHA-256 |
|---|---|
| `moved.dll` | `23eb1c02e7fa4a20400512f4532524490b996bd124c005e84a6276f3ec845869` |
| `moved.pdb` | `a8c382f69000ea4869396d9ccff016b79189321251f432cf659f96f4990d9c2d` |
| `moved.so` | `6c84e2a95e1ccb37ca7519421e1f4eec04331132b8ea1274f243be01caf18a29` |

Pointers to a class the source reads as pointers to one of its bases at the same address, which C++
moves where it converts them itself, pointers it does convert (`stepped` on), and the places one could
miss: overloads, references, strings, many arguments, chains (`over_tag` on).
Read by the test `a_pointer_read_as_another_class_keeps_its_address`.
