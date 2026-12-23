# typed_calls

`calls.cpp` built by `build.sh`: `calls.dll` with `calls.pdb` by MSVC 14.50 (cl.exe 19.50.35741, x64,
`/O2`) under Wine with msvc-wine, without the C runtime, and `calls.so` by g++ 13.3.0 (`-O2`) with its
DWARF. Synthetic names only; neither is ever run. SHA-256:

| File | SHA-256 |
|---|---|
| `calls.dll` | `98d2a6b719d5b042938ac4b258cbb6c6df60e001827b520c3e6c6062133688b6` |
| `calls.pdb` | `602390c8973c8754b09bc68fb0735e0ef9983cbc49db1c528a3a776be99fb946` |
| `calls.so` | `716c6a82edcd42ff7bb9cd930f39e03413dfb55a538c59daa1c91eef41faeca5` |

Calls whose callee's prototype says what they pass and give: `bool` and enum arguments, functions that
return nothing, an enum chosen, switched on and stored, objects of the frame that a callee or a
constructor is given, and a value passed as `int64_t &&`. Read by the tests
`a_call_reads_as_its_prototype_declares_it` and `a_frame_object_has_the_type_its_callee_takes`.
