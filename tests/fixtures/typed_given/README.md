# typed_given

`given.cpp` (with debug information) and `bare.cpp` (without) built by `build.sh`: `given.dll` with
`given.pdb` by MSVC 14.50 (cl.exe 19.50.35741, x64, `/O2`) under Wine with msvc-wine, without the C
runtime, and `given.so` by g++ 13.3.0 (`-O2`). Synthetic names only; neither is ever run. SHA-256:

| File | SHA-256 |
|---|---|
| `given.dll` | `5706d9666f63cebbfce3998c51bb17cbe4017e9a8f7f4ee6d61c8e7728dd718d` |
| `given.pdb` | `52ff8b136be8478db9088ea00c06848fab002bd501b201bed762c1a396867da9` |
| `given.so` | `5299acfaa0dedb480254df76b0358235387753d918ea7869fa468cbbc6b0c059` |

Pointers given to a callee's reference parameter, references a callee returns, and a function with no
prototype of its own whose parameter's type a call tells. Read by the tests
`a_pointer_given_to_a_reference_is_its_object` and `a_parameter_a_call_types_is_declared_so`.
