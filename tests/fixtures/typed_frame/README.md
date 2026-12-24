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
| `shared_o0.so` | `4c69505cd906835369c16a4db84f480339465029918e452cb022123674d2f22c` |
| `shared_o1.dll` | `2bf6c0d698a355c0260dab7b39e6169b6f76a276d55105c32e4006f15738fee7` |
| `shared_o1.pdb` | `9c6b033ce7bba978341478d1b78cd146f7f345d64aab8b48c1dc9852064bb1e7` |
| `shared_o1.so` | `18da0b1b7596f143e9d0ccc8580eb0042f5a374b1326f8a688c728859ca596d3` |
| `shared_o2.dll` | `5c3eadb274845e3adaa18da92f526a1d62ad0a999b77c8e266165f08452ff2a5` |
| `shared_o2.pdb` | `f092f026b302b0379aa031b33b203f74fea42a1119dbaac7397f21aa5c597caa` |
| `shared_o2.so` | `8755cbf8eb3609e4c3d0470affbf18952a3e15d485df0ad60b9e482ada7fdcba` |
| `shared_od.dll` | `8924141953747f734f879f8c2f8a73f4a77625a5c68d37b5dd7bae691717913a` |
| `shared_od.pdb` | `2a6d1ab06e94fa7bf47efbb14aa8e09f8216aca7d8577132a802c5123cd4b68a` |

Locals in the frame whose types the debug information has: an object with a constructor, an array,
two objects of two scopes (in the same bytes when optimized by g++), a union, scalars whose address
is and is not taken, and a pointer of which the address of a member is passed on.

`shared.cpp`, built the same way as `shared_*`, and as `shared_o1.so` too: one variable after another
in the same bytes of the frame, those of two blocks and those of a block and of an inlined function.
