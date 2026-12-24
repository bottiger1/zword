# typed_loads

`loads.cpp` built by `build.sh`: `loads.dll` with `loads.pdb` by MSVC 14.50 (cl.exe 19.50.35741, x64,
`/O2`) under Wine with msvc-wine, without the C runtime, and `loads.so` by g++ 13.3.0 (`-O2`) with its
DWARF. Synthetic names only; neither is ever run. SHA-256:

| File | SHA-256 |
|---|---|
| `loads.dll` | `0e8490c3cdecc71cea957358cb3c773b64da3a5ac38e0648bc5b53582885ed0e` |
| `loads.pdb` | `816608a198f56802a02a692f083c0134c3596c240f4b886c7a33794858dcc623` |
| `loads.so` | `9b485ff113be1c890b9edf709337653b397b237fabcc29b2fb40291290a45b48` |

Pointers loaded from members, the address of a global in a pointer, members of a union read as a
number, a `float` or a pointer, and elements of global arrays, with the cases whose type or array the
code does not tell. Read by the test `loaded_values_have_the_declared_type`.
