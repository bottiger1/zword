# typed_objects

`objects.cpp` built by `build.sh`: `objects_od` and `objects_o2` (`.dll` with `.pdb`) by MSVC 14.50
(cl.exe, x64, `/Od /GR` and `/O2 /GR`) under Wine with msvc-wine, without the C runtime, and
`objects_o0.so` and `objects_o2.so` by g++ 13 (`-O0 -g`, `-O2 -g`). `notes_od` and
`notes_o2` (`.dll` with `.pdb`) are `notes.cpp` with debug information and `notes_lib.cpp` without
(no `/Z7`), by the same MSVC with `/Od` and `/O2`. `mirrors_o2.dll` (with
`.pdb`) is `mirrors.cpp` and `waits_o2.dll` `waits.cpp`, by the same MSVC with `/O2`; `once_od.dll` and
`once_o2.dll` are `once.cpp`, with `/Od` and `/O2`, and `once_o2.so` by g++ 13 with `-O2 -g`.
`carry_o1.dll` (with `.pdb`) and `carry_o2.so` are `carry.cpp`, by the same MSVC with `/O1` and by g++ 13 with `-O2 -g`;
`ranges_o1.dll` (with `.pdb`) and `ranges_o2.so` are `ranges.cpp`, likewise;
`reads_o1.dll` (with `.pdb`) and `reads_o1.so` are `reads.cpp`, with `/O1 /GR-` and `-O1 -g -fno-rtti`,
and so are `names_o1.dll` and `names_o1.so` of `names.cpp` (`/utf-8`);
`copies_o1.so` is `copies.cpp` by g++ with the same flags. `pads_o1.so` and `pads_o2.so` are `pads.cpp`
by g++ with `-O1 -g` and `-O2 -g` and with exceptions; `pads_o2.dll` and `faults_o2.dll` are `pads.cpp` and
`faults.cpp` by the same MSVC with `/O2 /EHsc /MD`, whose bytes differ from build to build. Synthetic names
only; none is ever run. SHA-256:

| File | SHA-256 |
|---|---|
| `carry_o1.dll` | `b0e8d0cab8446cec159ddbf9bb1a0c57b70a1808e8982862ef0193d9a71a1791` |
| `carry_o1.pdb` | `5bea60580982811eb934f95116d159ccf83b53a4f75bca3329365820b0d3f572` |
| `carry_o2.so` | `4b8f4026f631a1a836f29185ed88cf7ad816b5516316665d60941a87d40bdc0c` |
| `copies_o1.so` | `1a346ccc3f3ac242818f6f41b4096d5be9cb814f17b711d52e79e8e63d0ed19a` |
| `faults_o2.dll` | `178a7b7604562f655f9384ed718b31e84cc8df966b2e48352f16ea4c5fc2c897` |
| `faults_o2.pdb` | `1b443e6d7f2432927024a834960adfbe26de1d231eda1349bed09e197eaeefb4` |
| `pads_o1.so` | `e476f93d5cf9ba64c59e73527375bf1c635e89bfc083abbac44660b3098da5d2` |
| `pads_o2.dll` | `ba5fb4ec71ced5432b1a4b3d29414182dfb3ce09dcbc8217e85aceadadcdce81` |
| `pads_o2.pdb` | `4a487219716ebf410936d4485c860aa4b74600d7244b6ecfc7a74a2418fd0797` |
| `pads_o2.so` | `91816ed7a4fa0ea43d8b3e28f34f8d0316bdd5351ad69787a80c0b15ef55caca` |
| `leaves_o2.dll` | `f0d190380025104d84b23d574165351bfea21cf74ef3347634e5f8b7410f5acc` |
| `leaves_o2.pdb` | `eb94907f1f23a5a89034a1af9885510ab148cbf2134c560612e6c1e5dbd1e741` |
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
| `once_o2.dll` | `fe9b34f1e4ad0e6452863cf324b89919a5e114896073361fef56eb4550954249` |
| `once_o2.pdb` | `5cafe994d72fae8db02c69c098352cecd5f83e78315641f11d522663a8af6209` |
| `names_o1.dll` | `4c49fdf605b0aeb9827e1b8fd2a2359e30d84afbfefced966ee7969a16c96cae` |
| `names_o1.pdb` | `e9c5c4ce9fe9045a2a603ad6c709bede7ac3ed00857679c4e25b66041814d8c1` |
| `names_o1.so` | `29eb682f086c92574fb88d05fcd04239b6c79edef55c849f5e90946ef2e2b657` |
| `once_od.dll` | `1aef8b37017785b5b8b9c3670addba97534c50591e603fc0b90de5d959f94e9c` |
| `once_od.pdb` | `85df1807e2e5d7125788341da256abf8bc4aff53e5ae288440210e3ccf54ca5c` |
| `once_o2.so` | `a46b1ed8b7b49d9d41e49c28d772c0bb29175796778a71567747a365a6b56dbd` |
| `ranges_o1.dll` | `73ba853ea184646edf84636cc2f2a028828ffe44912e67f96d196908711abadb` |
| `ranges_o1.pdb` | `b7305f92f5a26e50d75247abaf1d39a3dcdaa38ec48e409cf525657290f48c6b` |
| `ranges_o2.so` | `2120bbf20e20887cc7bbb0fb7bccd033eb9708b393de69264e39788d62f550e4` |
| `reads_o1.dll` | `90e44038841fa439c6ad66bf35f1fa980eaeb2228dbd5dcfcab82f43b1ffd32b` |
| `reads_o1.pdb` | `badc94557123dd6119e213f7e8b5234d3190e356e1a27062837ee5cea9887676` |
| `reads_o1.so` | `2af12f654b915de4e5eb9e0e69575a186c1ccbbe11092759b837a60c330df70e` |
| `waits_o2.dll` | `b67922f6c6f308057abffc4e4c0552b00df68e5b4b7016daff00a595d12f9bb6` |
| `waits_o2.pdb` | `0780f8b5f29ec42bceb359d15e4a3bf0d33c1aa57fd5f50e36d5cba34978c6e0` |
