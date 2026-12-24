# typed_slots

`slots.cpp` and `lib.cpp` built by `build.sh`: `slots.dll` with `slots.pdb` by MSVC 14.50 (cl.exe, x64, `/O2`)
under Wine with msvc-wine, without the C runtime. Synthetic names only; the image is never run. SHA-256:

| File | SHA-256 |
|---|---|
| `slots.dll` | `0e9ff20a8eccf5359d75f3e9d60f187d00153b13b425e43fd32ac8333b7023a2` |
| `slots.pdb` | `4eda47c6511867489c59c8c7284e37ef4cd9dd79dde5a7f268e793be2c8db1bf` |

Every callee computes with the bits of its stack parameter as a `float`; some declare it as a `float`, others
as an integer, an enum or a structure, in the PDB or by a decorated name only. Read by the test
`a_stack_argument_is_what_its_parameter_is_declared_as`.
