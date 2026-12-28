# typed_temps

`temps.cpp` built by `build.sh`: `temps.dll` with `temps.pdb` by MSVC 14.50 (cl.exe 19.50.35741, x64,
`/O2`) under Wine with msvc-wine, without the C runtime, and `temps.so` by g++ 13.3.0 (`-O2`) with its
DWARF. Synthetic names only; neither is ever run. SHA-256:

| File | SHA-256 |
|---|---|
| `temps.dll` | `b9fb618b0a4abc4c3bd95d5c56898c50b1938c1677cbf62698fd6f0cb79f30a3` |
| `temps.pdb` | `e620fdaf22beb5e17d3e14944354c50629b529f8ad5004210e5cf4ebebee6b06` |
| `temps.so` | `cc914acdef96621d33004787aa9a3fb60e777ac95cf6c509dce4e7addd6b3568` |

Temporaries, which the debug information has no variable for: one a virtual function takes, two a
function returns in memory, objects of classes whose constructors are inlined down to that of the
base, two classes in one place of the stack, and temporaries whose place is a small structure's or an
array's afterwards or in another branch.
Read by the test `an_object_without_a_variable_has_the_type_its_calls_and_tables_say`.
