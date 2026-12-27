# typed_temps

`temps.cpp` built by `build.sh`: `temps.dll` with `temps.pdb` by MSVC 14.50 (cl.exe 19.50.35741, x64,
`/O2`) under Wine with msvc-wine, without the C runtime, and `temps.so` by g++ 13.3.0 (`-O2`) with its
DWARF. Synthetic names only; neither is ever run. SHA-256:

| File | SHA-256 |
|---|---|
| `temps.dll` | `5e7e171deed1ed11ee168e81e11de85986ae828174180ce4cc9ed6d18cc2c476` |
| `temps.pdb` | `ccd7fda4505d72d0433b540482b7a46e4b701a61368ea1e5119c4fcf1cd0df25` |
| `temps.so` | `1ae5f67ba59a33d919ae703ca58c3ef861ada5fea1f70cd34fa17ad9e988de59` |

Temporaries, which the debug information has no variable for: one a virtual function takes, two a
function returns in memory, objects of classes whose constructors are inlined down to that of the
base, and two classes in one place of the stack.
Read by the test `an_object_without_a_variable_has_the_type_its_calls_and_tables_say`.
