# typed_call_halves

`halves.cpp` built by `build.sh`: `halves.dll` with `halves.pdb` by MSVC 14.50 (cl.exe, x64, `/O2`)
under Wine with msvc-wine, without the C runtime, and `halves.so` by g++ 13 (`-O2`, DWARF).
`order.cpp` the same at `/O1`, `/O2` (`order_c1`, `order_c2`), `-O1` and `-O2` (`order_g1`, `order_g2`).
Synthetic names only; neither is ever run. SHA-256:

| File | SHA-256 |
|---|---|
| `halves.dll` | `e384b52b9e5df0a63d0520f1e2192144a95ef0db3d80961d1ca779ca4c954e1d` |
| `halves.pdb` | `7761a72904498f1333ec8efa99be9bf9746c44cb618ea8064dcbb300f8d26e1b` |
| `halves.so` | `6278022c7923f8869a45e6133cbf0a4192396da00f9aa44b1051e3a28e6e4093` |
| `order_c1.dll` | `29a708ecb2aea1cd2f74c8c3dcd08ab61f73b37a8e1718f405ca8d1e9449c837` |
| `order_c1.pdb` | `8726c68270396d3beb9eb247e2cc34b9233c0a3ca70d72c32f84a4f5c7a5680d` |
| `order_c2.dll` | `ed1b89d0b70a69da98959383be729532b03e2a0b40bf85ad218282e2bee5eeb3` |
| `order_c2.pdb` | `76be00441f343cc99c6befdb326819e2ad85408a9fd45a0492777769e6c2abae` |
| `order_g1.so` | `e4261e3f5ff69c057310f06fbbfde14b1704303c1b844d74e9eace2428a074c5` |
| `order_g2.so` | `efeb06a351987a726d3fb05b009302f4404919b19f5c68499073299157deae2e` |

Callers that keep the low 4 bytes of a `double` result, callers that keep a whole result, of the
fixture's own functions and of C library functions without types (`runtime.cpp`). In
`order.cpp` another call stands before such a call, or the variable takes a half again in a loop. Read by
`tests/typed_call_halves.rs`.
