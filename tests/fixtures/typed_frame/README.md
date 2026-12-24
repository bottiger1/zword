# typed_frame

`frame.cpp` built by `build.sh`: `frame_od`, `frame_o1` and `frame_o2` (`.dll` with `.pdb`) by MSVC
14.50 (cl.exe, x64, `/Od`, `/O1`, `/O2`) under Wine with msvc-wine, without the C runtime, and
`frame_o0.so` and `frame_o2.so` by g++ 13 (`-O0 -g`, `-O2 -g`). Synthetic names only; none is ever
run. SHA-256:

| File | SHA-256 |
|---|---|
| `frame_od.dll` | `a753ebc8c998455d03fa80a242bb1de1bce2031c5eed00ed1105d020bebe28c3` |
| `frame_od.pdb` | `25212428f37f8ed9d6733eba0e41d98b66bbe851afc840693531341655c3c70f` |
| `frame_o1.dll` | `ec8623e739383749a06de27f6ff1830238d72c0438846149db88ce7674f73204` |
| `frame_o1.pdb` | `7a8743a8419e1fb08fa4cd3a99aae0466d7a1a4a3ab13bbaf065acff1b2a8614` |
| `frame_o2.dll` | `f27529c27f09ad594e4442ee142851ca6910d166ad7c3d38d54b3eeaab3a0e25` |
| `frame_o2.pdb` | `3068bfad197177bdba668f21979c2a52098d2332540dfbc0a43ea748edb1c9eb` |
| `frame_o0.so` | `ab4ab29b1fa8196154a43b0e18e424d5fa9fb8fe1150fd892587240542919f70` |
| `frame_o2.so` | `00ac8a17b3a29b24f6f7f74c2a18e36138425d3faf7d76ea1f5620ec07fdd00f` |
| `shared_o0.so` | `e14aa7e03eca0b469aca49af9732e20b0fa1429739a2d3c200d58d975a50db12` |
| `shared_o1.dll` | `c04b077ca782d551a035768fda944aa41f4a7c91a7d9016731d4963629543b54` |
| `shared_o1.pdb` | `f043ba297772113262bd44f65abd023cef5f6b1c7169a5f05855b79fc1a3d165` |
| `shared_o1.so` | `0040af8d7bdd1ced2c773864eea82842fffbaff93e457a631093306b532bf4bb` |
| `shared_o2.dll` | `fbd9de9d4e364160803f44cb0174831af26dfe35ca4348d139dae50cc496dae1` |
| `shared_o2.pdb` | `9aff63960c90a5f3dc204acdd2fbe40d5643fb49090fc0414323630eef70e9ea` |
| `shared_o2.so` | `cb55668bdc8056155ddb26023a4ae95a6ac5d45f8988db59c9761da4b90acf32` |
| `shared_od.dll` | `c3fd57ddb7e47509993cffdcb5ca1ec959ef6e0850703c01ed468530081d5f5a` |
| `shared_od.pdb` | `b061a56ea7254ebdfea8b5060b034752eebd8f70df80f1510e4b3f2bc96910b9` |

Locals in the frame whose types the debug information has: an object with a constructor, an array,
two objects of two scopes (in the same bytes when optimized by g++), a union, scalars whose address
is and is not taken, and a pointer of which the address of a member is passed on.

`shared.cpp`, built the same way as `shared_*`, and as `shared_o1.so` too: one variable after another
in the same bytes of the frame, those of two blocks and those of a block and of an inlined function.
