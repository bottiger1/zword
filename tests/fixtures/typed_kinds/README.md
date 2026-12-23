# typed_kinds

`kinds.cpp` built by `build.sh`: `kinds.dll` with `kinds.pdb` by MSVC 14.50 (cl.exe 19.50.35741, x64,
`/O2`) under Wine with msvc-wine, without the C runtime, and `kinds.so` by g++ 13.3.0 (`-O2 -g`).
Synthetic names only; neither is ever run. SHA-256:

| File | SHA-256 |
|---|---|
| `kinds.dll` | `bd504fddb1cca34e1dd688bf3f7f7ecf1a43c7239e50e41d5765078646252404` |
| `kinds.pdb` | `f44752d45701c204b179dd70ec33c34e550538986172ae4d34881628c8a9ef79` |
| `kinds.so` | `9bcce32d7d0f4d7ee3602b2eb79d0feffdb67614bfbbd8a11414a15fee1da9ca` |

References to a float whose bits are read or written as an integer, to an integer that holds a
float, and both of the declared kind. Read by the test `a_reference_of_another_kind_is_cast`.
