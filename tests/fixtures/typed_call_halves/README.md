# typed_call_halves

`halves.cpp` built by `build.sh`: `halves.dll` with `halves.pdb` by MSVC 14.50 (cl.exe, x64, `/O2`)
under Wine with msvc-wine, without the C runtime, and `halves.so` by g++ 13 (`-O2`, DWARF).
`order.cpp` the same at `/O1`, `/O2` (`order_c1`, `order_c2`), `-O1` and `-O2` (`order_g1`, `order_g2`),
`pairs.cpp` too (`pairs_c1`, `pairs_c2`, `pairs_g1`, `pairs_g2`), `arms.cpp` (`arms_c1`, `arms_c2`, `arms_g1`, `arms_g2`) and
`handed.cpp` (`handed_c1`, `handed_c2`, `handed_g1`, `handed_g2`).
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
| `pairs_c1.dll` | `15192c1e5c4b4464b1d411652e27fae97e701bec28c378024979a3d31807e5c8` |
| `pairs_c1.pdb` | `9cf08c6b89b080df356184a93fe7e5ce99a52ad36c1ca7133f0bed657f62bb7d` |
| `pairs_c2.dll` | `5fcb73d244b2e2ebdb37593b59062e61170e41332a2f704ef0c8c6149d5bc893` |
| `pairs_c2.pdb` | `ff0430857502dc9360f4e5d132e4c310d7827f4b7804b52ca61974f28f15968b` |
| `pairs_g1.so` | `452fd5c17dbbce40434e6d38e855e6b2efc9ed22e4caac75f7a340b8edb05bed` |
| `pairs_g2.so` | `4f3d360631c77ccf78dd76f82dda0ef06f939eeec101e03a8669d2f9eb262109` |
| `arms_c1.dll` | `38b5ed0afdb1a10a88fd063ac1409d07125c599263cb3a1aa2d4d23ea1de3bef` |
| `arms_c1.pdb` | `09958ee60247dc50fdeaef5cc2c7b258e51998a149694d6f1ceb9acc876c0214` |
| `arms_c2.dll` | `b6845e94ac7050dd707b4f6da06ca95f797909c0aaee7943ba2d2efbbd11488b` |
| `arms_c2.pdb` | `e7eb7cd240da290276ab95a9971f08ed70f1d02c9d14e92431adf56a1a26aca7` |
| `arms_g1.so` | `374be070ef648b4da2a5b9b0be7bee9ebd6246942883600f103858cb891268c7` |
| `arms_g2.so` | `c6a45ebc970cb86bef8c13d9f092d488015be6c7a0eb18d3c8c744176ad26f79` |
| `handed_c1.dll` | `a9f7d6bee8eb50b6cab606cfe245a0ac5efbd8489a29d97e9b8e441eef79dcc7` |
| `handed_c1.pdb` | `2fa9cf4c95722431ac1ec4d729745f23c5be2a72dbe57ff7f884cd015839193d` |
| `handed_c2.dll` | `db2fb5371b05ff69ccd4a6cf84d5b958853c78f38bf1fdb9cadcc9f24d256523` |
| `handed_c2.pdb` | `41d1163855ec2944f6332abca99312bf08e0a9e244a1438f04e9bfed3e713826` |
| `handed_g1.so` | `68f8688bfa6dc0eddda8c6834b0d183016feb30ea86c735fc92b39e105b97c17` |
| `handed_g2.so` | `7348d3cf2349043b81b6d4941f6ec1a385b4ce366e7ab024aabd3733191835ec` |

Callers that keep the low 4 bytes of a `double` result, callers that keep a whole result, of the
fixture's own functions and of C library functions without types (`runtime.cpp`). In
`order.cpp` another call stands before such a call, or the variable takes a half again in a loop; in `pairs.cpp` the
text declares the variables together; in `arms.cpp` the call stands behind a condition; in `handed.cpp` the callee's
own code does not show the width, and callers hand the result on. Read by
`tests/typed_call_halves.rs`.
