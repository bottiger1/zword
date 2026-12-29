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
| `packed_o0.so` | `dc535ee3d7321eb950070b57d5367795279c87011ba7010479b084a03955bd3f` |
| `shared_o0.so` | `61d7f45d0b21a7a4643d26e85d3d8ce37c1dc8f7a93c3546fa037318270cbeae` |
| `hard_o0.so` | `7fd70a07fadb27342f60c2a80493ae8c4d323f1a022d27a8ad8796a85429f077` |
| `part_o0.so` | `cba37a94ea3f3f8f96302aa29c84c062eb9dd304d933a08d965d0e3bfa0a9bed` |
| `shared_o1.dll` | `adeb97ad23fc64a1e0c31ac669ca047817fd577a90259036d78edadace5e67d8` |
| `shared_o1.pdb` | `8b19555ef7a5061cd880abde2233087a8d17819bad11563af0a3eb6d4675ca16` |
| `shared_o1.so` | `bcf7bd7bea9ef295d4bc67df6e1ace561913674a847aaf88d3a48817342d1f94` |
| `shared_o2.dll` | `a52c9e244524fbbbc25c939eb62c408ec92bf7c7b74a17cd24d3789de335b573` |
| `shared_o2.pdb` | `da413668e9c9c81d4a7a8b905673f181b4e23cfc166868c9fcb51f27edeb4bdd` |
| `shared_o2.so` | `bb8dfc24e56345922ff789b4e36f37b11b25b0f92532a92205117714e8ca5f87` |
| `shared_od.dll` | `81605b9728d8a990c0604ba18a149a74d25bd2a158b601b3d39b90303a2659ba` |
| `shared_od.pdb` | `90d812c6eb85948910555f22eef863e432a030e3cc61b160fdb5a3b620e639e1` |
| `bindings_od.dll` | `b15c53af16f77e66a6ced71f91788df5412dfc9fddea99f042e4f6b8d7c55bb9` |
| `bindings_od.pdb` | `6ffc31b83818d44848d816c9c5427807763752cc1c91b64b6093798590a70b6b` |

Locals in the frame whose types the debug information has: an object with a constructor, an array,
two objects of two scopes (in the same bytes when optimized by g++), a union, scalars whose address
is and is not taken, and a pointer of which the address of a member is passed on.

`shared.cpp`, built the same way as `shared_*`, and as `shared_o1.so` too: one variable after another
in the same bytes of the frame, those of two blocks and those of a block and of an inlined function.
`packed_o0.so` is `shared.cpp` at `-O0` with `-fstack-protector-strong`, for which g++ packs the frame.
`hard_o0.so` and `part_o0.so` are `hard.cpp` at `-O0`: with `-fhardened` (g++-14), which turns the protector on and
is not recorded, and with `-fno-stack-protector` and `o_void` optimized by its attribute.

`bindings_od` is `bindings.cpp` by the same MSVC, `/Od /std:c++17`: structured bindings, whose parts the PDB names as
variables of their own, given to callees that write the whole object; and variables that are what they look like.
