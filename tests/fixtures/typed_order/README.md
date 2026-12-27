# typed_order

`order.cpp` built by `build.sh`: `order.so` by g++ 13.3.0 (`-O2`) with its DWARF, and `order.dll` with
`order.pdb` by MSVC 14.50 (cl.exe 19.50.35741, x64, `/O2`) under Wine with msvc-wine, without the C
runtime. Synthetic names only; neither is ever run. SHA-256:

| File | SHA-256 |
|---|---|
| `order.dll` | `06061424d32a4cd2f22ca8021c65960ad19ec7ceaa76928e5c2bb38fff89b7e3` |
| `order.pdb` | `60a4b66ac2779276d5b9b6a653b9ab0750a42ac4bb5514b875a0930929def91c` |
| `order.so` | `81a5777e4536b51fd7a4601a67336b48abf85d5753a71e66fc6f4220b780ff59` |

Functions that take numbers and integers in turn. System V passes them in registers of their own, and
only the prototype says how they are mixed. Read by the test
`a_call_lists_its_arguments_as_the_prototype_does`.
