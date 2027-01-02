# handed_void

`handed.cpp` built by `build.sh`: `handed.dll` by MSVC 14.50 (cl.exe, x64, `/O2`) under Wine with
msvc-wine, without the C runtime and without a PDB, and `handed.so` by g++ 14 (`-O2`), stripped.
Synthetic names only; neither is ever run. SHA-256:

| File | SHA-256 |
|---|---|
| `handed.dll` | `8cbfb2240a47f42e13f267e9307be59d87c88b2847a3937e956b58582332b09a` |
| `tables.dll` | `cd11420437448a192d6c326742a0fc17df8f569ef993f8a1fac42227e57ab975` |
| `handed.so` | `153b644a1732e1fd5e93c701bda620794759f0f285ccc1ba1af7173619277dd2` |

Functions that end in a call of a function that returns nothing, and value functions of nearly the
same code. Read by `tests/handed_void.rs`.

`tables.cpp` (`tables.dll`, the same compiler with `/MD`, no startup code): tables of functions the
program hands `_initterm` itself and uses in another way as well. Addresses of its `static` functions:
`shared_a` 0x180001000, `shared_b` 0x180001010, `quiet_a` 0x180001020, `quiet_b` 0x180001030,
`walked_a` 0x180001050, `walked_b` 0x180001060, `part_a` 0x180001070, `part_b` 0x180001080.
