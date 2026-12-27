# typed_order

`order.cpp` built by `build.sh`: `order.so` by g++ 13.3.0 (`-O2`) with its DWARF, and `order.dll` with
`order.pdb` by MSVC 14.50 (cl.exe 19.50.35741, x64, `/O2`) under Wine with msvc-wine, without the C
runtime. Synthetic names only; neither is ever run. SHA-256:

| File | SHA-256 |
|---|---|
| `order.dll` | `2f644449e8e658cc35f2f2639e42482dd2ab14c1c59e777eeafa6038d2f83415` |
| `order.pdb` | `fc08cf4757cb99a9769526869b1d3ef1aef27ee8b0ae0c15ec07401f2403ca7b` |
| `order.so` | `8669540f35ef6a994779f75bf76d710ffe645549f0e0aa730ee9e8b238f1f06c` |

Functions that take numbers and integers in turn. System V passes them in registers of their own, and
only the prototype says how they are mixed. Read by the test
`a_call_lists_its_arguments_as_the_prototype_does`.
