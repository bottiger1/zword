# typed_objects

`objects.cpp` built by `build.sh`: `objects_od` and `objects_o2` (`.dll` with `.pdb`) by MSVC 14.50
(cl.exe, x64, `/Od /GR` and `/O2 /GR`) under Wine with msvc-wine, without the C runtime, and
`objects_o0.so` and `objects_o2.so` by g++ 13 (`-O0 -g`, `-O2 -g`). `notes_od` and
`notes_o2` (`.dll` with `.pdb`) are `notes.cpp` with debug information and `notes_lib.cpp` without
(no `/Z7`), by the same MSVC with `/Od` and `/O2`. `mirrors_o2.dll` (with
`.pdb`) is `mirrors.cpp` and `waits_o2.dll` `waits.cpp`, by the same MSVC with `/O2`; `once_od.dll` and
`once_o2.dll` are `once.cpp`, with `/Od` and `/O2`. Synthetic names only; none is
ever run. SHA-256:

| File | SHA-256 |
|---|---|
| `mirrors_o2.dll` | `c008a77356003ff7602fad0b18320a878971d0d49592629ce0f6a43ce664cff3` |
| `mirrors_o2.pdb` | `46da4968409faac2730850f93a27346bde669e37f3b3a74125b2ade47e8f2d34` |
| `notes_o2.dll` | `760ee6d64afead7540aecd9d1e4479bcbb56e6a846230d21811909e8fe078896` |
| `notes_o2.pdb` | `69a2023a402224e23f2daf5143a7721dd7822738cf350c3f894c1ed6cd7f3ede` |
| `notes_od.dll` | `2a69629c729aa63f8e35d4a0b335ca13ec9270535482e59427757953547aac27` |
| `notes_od.pdb` | `b9a2036d0a722f95fd072db1d89ac3b5678c18d56c5c488e0a21ef592f25770b` |
| `objects_o0.so` | `8e5f11015377f549490f86029156bba90eb56936482ecbe223d8807354c0cb24` |
| `objects_o2.dll` | `9f7e5d1acbc564a36ae43c5051d1e902a0ba91f0c18fefb0b508ac176605eadc` |
| `objects_o2.pdb` | `17d8bbbf23f29ded267e48e927a2ef01b5e0910cec32c48ea4ce3f0bde9c5f05` |
| `objects_o2.so` | `c5fe1eb7d04cbe5e15d4eaf0e392b7495c5ff440fcedb020717e66d50a1f5d44` |
| `objects_od.dll` | `31638c9fe7ba4b2108c44cc6a9b813af0d17ddb911a77832e8edcef3ada2e8fa` |
| `objects_od.pdb` | `a7bc87143d3eb19f40c7406141e9a04b2d1bbb19b741f5fc7c4b4cef99b84de7` |
| `once_o2.dll` | `3b59871e9cfd7515b29ff441793edd4fb3fbd28fdb6c05d182852af1674399d9` |
| `once_o2.pdb` | `27694a7a3ecbfc678a67554687a5a166ffe8404a3fcd63bd081c63627a56a615` |
| `once_od.dll` | `fc11ba52bd74735c71a2bd093f007fee5c09fcb4d268aa6a6067ece9ba99d4f9` |
| `once_od.pdb` | `aaf1b37e139afb4b47cfc2ae905e18c48544bf503a551de9a992372f66065912` |
| `waits_o2.dll` | `b67922f6c6f308057abffc4e4c0552b00df68e5b4b7016daff00a595d12f9bb6` |
| `waits_o2.pdb` | `0780f8b5f29ec42bceb359d15e4a3bf0d33c1aa57fd5f50e36d5cba34978c6e0` |
