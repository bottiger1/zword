# typed_negated

`negated.cpp` built by `build.sh`: `negated.dll` with `negated.pdb` by MSVC 14.50 (cl.exe 19.50.35741, x64,
`/O1`) under Wine with msvc-wine, without the C runtime, and `negated.so` by g++ 13.3.0 (`-O2`) with its
DWARF. Synthetic names only; neither is ever run. SHA-256:

| File | SHA-256 |
|---|---|
| `negated.dll` | `a6a5558401a0ef3ab310c36de0aa00a6e9d19ce2c001ce1fb932749933d4fad4` |
| `negated.pdb` | `f84699999ad19597e95b6add4cc6383d1fa5dcdf8da2f21fed0845589451d277` |
| `negated.so` | `f2bd39035388fc49dce062b015af79d425c5c14428bf368b5fa67e257bfb2902` |

Negated values and products of signed integers that the source computes unsigned, and parameters whose
signed type is a typedef inside a class template, a class or a namespace.
Read by the tests `a_negated_value_wraps` and `a_type_named_in_a_template_has_its_sign`.
