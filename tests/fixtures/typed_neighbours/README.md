# typed_neighbours

`neighbours.cpp` built by `build.sh`, once for each `CASE`: `n1.dll` to `n5.dll` with their PDBs by MSVC
14.50 (cl.exe 19.50.35741, x64, `/O2`) under Wine with msvc-wine, without the C runtime, and `n1.so` to
`n5.so` by g++ 13.3.0 (`-O2`) with their DWARF. `plain.cpp`, the array of case 4, has no debug information.
Synthetic names only; none is ever run. SHA-256:

| File | SHA-256 |
|---|---|
| `n1.dll` | `47ece0a4a626a7440130398fc58560db425f61e07c8f17b22f2af76bd2a64bf8` |
| `n1.pdb` | `004399b1686a017d4a3f8d3acb467adfab4f99646853b239baeb6d1a65e3e124` |
| `n1.so` | `5d363214ed1882cecad08eb1901fae51485cf4a7025682a6a7d5cbd8b22a496e` |
| `n2.dll` | `496fc805b13cb889d8188da1445b1ddb99a38a21fd42645d223b94eb1c177328` |
| `n2.pdb` | `d21e73631a6eefd6eb7da3b04dba4dfe8f35559398e678a4b784946da14a155b` |
| `n2.so` | `e962c4dafab60f863d17050f4e168f15623f4ca18a41edb48393bb9a3bf1fb01` |
| `n3.dll` | `3d0fa7d69098c7ab9da7bb9dcb322cdf709dd848e7b49bd657d52d7ff7ee0334` |
| `n3.pdb` | `90a05af589a22d347cd51c784a3da4687eafcfb04c235ddcb240d453f218699f` |
| `n3.so` | `b4289f93027272c98a50bf53c5fc0f541b3c481fb2db8cd21b7426bf5f980d35` |
| `n4.dll` | `83a2ec28da720160d30267e28bae802ba93e9e28f6a9a5376f35cc2b09bd45ff` |
| `n4.pdb` | `50b205da4963dcf8f439e8f4b4252fd048c875a9d5e48ed44a92cdedaacd1e1b` |
| `n4.so` | `836a760a63517e1108f016e0d2498844836a6f426aab9f8773618c1fba6f76d7` |
| `n5.dll` | `3fa74fc2291be742692f0b629db30c8e4ff85fb2439355b6602896592877e297` |
| `n5.pdb` | `fe8bea45ae7d91376102024dc9f26e1fc100986287552949ff0040e2a7ac7a9a` |
| `n5.so` | `7a8835e29a11c860499c51f89f7aee806c498ef3b8fb476b73686ebb640e8eb2` |

Elements of global arrays with an index nothing bounds, where another array, one of the same element size, one
without a type or only numbers stand before them. The address in the code is that of one array and, with
another constant in the index, of the other. Read by the test
`an_element_is_of_the_array_its_address_lies_in`.
