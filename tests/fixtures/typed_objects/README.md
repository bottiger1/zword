# typed_objects

`objects.cpp` built by `build.sh`: `objects_od` and `objects_o2` (`.dll` with `.pdb`) by MSVC 14.50
(cl.exe, x64, `/Od /GR` and `/O2 /GR`) under Wine with msvc-wine, without the C runtime, and
`objects_o0.so` and `objects_o2.so` by g++ 13 (`-O0 -g`, `-O2 -g`). Synthetic names only; none is
ever run. SHA-256:

| File | SHA-256 |
|---|---|
| `objects_o0.so` | `8e5f11015377f549490f86029156bba90eb56936482ecbe223d8807354c0cb24` |
| `objects_o2.dll` | `9f7e5d1acbc564a36ae43c5051d1e902a0ba91f0c18fefb0b508ac176605eadc` |
| `objects_o2.pdb` | `17d8bbbf23f29ded267e48e927a2ef01b5e0910cec32c48ea4ce3f0bde9c5f05` |
| `objects_o2.so` | `c5fe1eb7d04cbe5e15d4eaf0e392b7495c5ff440fcedb020717e66d50a1f5d44` |
| `objects_od.dll` | `31638c9fe7ba4b2108c44cc6a9b813af0d17ddb911a77832e8edcef3ada2e8fa` |
| `objects_od.pdb` | `a7bc87143d3eb19f40c7406141e9a04b2d1bbb19b741f5fc7c4b4cef99b84de7` |
