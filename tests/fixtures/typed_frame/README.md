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
| `shared_o0.so` | `829a7dc9bf66352d96f15fed345ed0b3f88b97a00e22b2f74794dba8e5e76622` |
| `shared_o1.dll` | `312856979910ac10a036bb35557415459e5f2bb5bcfedc801b86433f6856703d` |
| `shared_o1.pdb` | `624e5e6f78c71fbfff31dddb14bf890cdea3233633505bc9a9bf5836d4014e00` |
| `shared_o1.so` | `297aa822f2bfd725cefd3272a453a12aa6d94a70a66d8fe49f4e823f711265d4` |
| `shared_o2.dll` | `f66c9bf34b280d0aad66df1aa9450cf54a1bf4fe6bdc569604fb449994d9b69e` |
| `shared_o2.pdb` | `6d065009425137857df52cd25299bbfed334243dbb25193c67e3f46790f5d6b1` |
| `shared_o2.so` | `53d1267f393aaf21e9890aca86c068090cd11a8a6c127452b22a43d28fb71384` |
| `shared_od.dll` | `58090bc1822d52b8eb7b076df2458481166741c6aaf60bec5a84490a764871d4` |
| `shared_od.pdb` | `d2fc7b1b95feb8c8e664ca53355bb15896347d66d2c76d9981e496ca0af40921` |

Locals in the frame whose types the debug information has: an object with a constructor, an array,
two objects of two scopes (in the same bytes when optimized by g++), a union, scalars whose address
is and is not taken, and a pointer of which the address of a member is passed on.

`shared.cpp`, built the same way as `shared_*`, and as `shared_o1.so` too: one variable after another
in the same bytes of the frame, those of two blocks and those of a block and of an inlined function.
