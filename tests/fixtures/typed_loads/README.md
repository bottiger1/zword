# typed_loads

`loads.cpp` built by `build.sh`: `loads.dll` with `loads.pdb` by MSVC 14.50 (cl.exe 19.50.35741, x64,
`/O2`) under Wine with msvc-wine, without the C runtime, and `loads.so` by g++ 13.3.0 (`-O2`) with its
DWARF. Synthetic names only; neither is ever run. SHA-256:

| File | SHA-256 |
|---|---|
| `loads.dll` | `c355d429c21e498bc5b941dbf64385df52b529f83be7c4e691039185bb6fdd48` |
| `loads.pdb` | `3848a341ffe6f3d648b795ccaffb678857b7f26fab8b85e4efa5f0ad8ed827b0` |
| `loads.so` | `a199baf4de7c9803fdb2e1bfc0ec750dc0d8f71024b4375b9c5327a1ca22933e` |

Pointers loaded from members, the address of a global in a pointer, members of a union read as a
number, a `float` or a pointer, elements of global arrays and pointers to a member, with the cases whose type or array the
code does not tell. Read by the test `loaded_values_have_the_declared_type`.
