# typed_order

`order.cpp` built by `build.sh`: `order.so` by g++ 13.3.0 (`-O2`) with its DWARF, and `order.dll` with
`order.pdb` by MSVC 14.50 (cl.exe 19.50.35741, x64, `/O2`) under Wine with msvc-wine, without the C
runtime. Synthetic names only; neither is ever run. SHA-256:

| File | SHA-256 |
|---|---|
| `order.dll` | `86e19ef977d93930471d2b60d0203a525aad721fc42b508665b81908816413d9` |
| `order.pdb` | `9d6b8999ba645ef7fab6298b573ff582fc3fe7763803e000fd86f9949915dc7f` |
| `order.so` | `05b7331827b8cfcf077d5221ee3e4a4c788e62d356b9133c49741a4133804857` |

Functions that take numbers and integers in turn. System V passes them in registers of their own, and
only the prototype says how they are mixed. Read by the test
`a_call_lists_its_arguments_as_the_prototype_does`.
