# typed_moved

`moved.cpp` built by `build.sh`: `moved.dll` with `moved.pdb` by MSVC 14.50 (cl.exe, x64, `/O2`)
under Wine with msvc-wine, without the C runtime, and `moved.so` by g++ 13 (`-O2`, DWARF).
Synthetic names only; neither is ever run. SHA-256:

| File | SHA-256 |
|---|---|
| `moved.dll` | `e8a343c17fc2e7bcc40162ec5cd7820f04880b6735a0f0db05ec9043846f9008` |
| `moved.pdb` | `e7d73c9083c7c635a60d7a7764ae6e3c4407bf5f370eed4c7b4b028e19e6f58a` |
| `moved.so` | `b762a34c498570c81c577babdc7dfafc1e09c085aef09e0d974610bb4459e9b0` |

Pointers to a class the source reads as pointers to one of its bases at the same address, which C++
moves where it converts them itself, pointers it does convert (`stepped` on), and the places one could
miss: overloads, references, strings, many arguments, chains (`over_tag` on),
names with letters outside ASCII (`letter_`) and a base that begins a class with virtual functions.
Read by the test `a_pointer_read_as_another_class_keeps_its_address`.
