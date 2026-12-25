# stated_tables

`tables.cpp` built by `build.sh`: `tables.dll` by MSVC 14.50 (cl.exe 19.50.35741, x64, `/O2 /GR-`) under Wine
with msvc-wine, without the C runtime, and `tables.so` by g++ 13.3.0 (`-O2 -fno-rtti`), stripped. Neither has
debug information or run-time type information. Synthetic names only; neither is ever run. SHA-256:

| File | SHA-256 |
|---|---|
| `tables.dll` | `4c6683c3a7b7977f47ac6b4a9d9146fea9ee806d56ffd434f68d8ccd59bcf54b` |
| `tables.so` | `3da5867d8315ce60f1e451158bf1a4f0b6f7236b3a6f5c8cbc77f3c90d6fa8e7` |

Calls of virtual functions and through tables of functions written by hand, whose types only a user can state.
Read by the tests `a_call_through_a_stated_table_names_its_member` and
`a_wrongly_stated_table_is_said_or_not_used`.
