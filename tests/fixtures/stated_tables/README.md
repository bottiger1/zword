# stated_tables

`tables.cpp` and `checked.cpp` built by `build.sh`: the DLLs by MSVC 14.50 (cl.exe 19.50.35741, x64, `/O2 /GR-`) under Wine
with msvc-wine, without the C runtime, and the `.so` files by g++ 13.3.0 (`-O2 -fno-rtti`), stripped. None has
debug information or run-time type information. Synthetic names only; none is ever run. SHA-256:

| File | SHA-256 |
|---|---|
| `tables.dll` | `4c6683c3a7b7977f47ac6b4a9d9146fea9ee806d56ffd434f68d8ccd59bcf54b` |
| `tables.so` | `3da5867d8315ce60f1e451158bf1a4f0b6f7236b3a6f5c8cbc77f3c90d6fa8e7` |
| `checked.dll` | `827c8dca234c1c7fe45f6d3e05b0cf32d17de5901fc00cfd5c3f3bd311458e2c` |
| `checked.so` | `fe71c3dadf6cea3b23369020dc2c80cce42c9200a865f2686cb2b7dba8a3b03d` |

Calls of virtual functions and through tables of functions written by hand, whose types only a user can state.
The calls of `checked.cpp` show the code how wide their results and numbers are, or do not.
Read by the tests `a_call_through_a_stated_table_names_its_member` and
`a_wrongly_stated_table_is_said_or_not_used`, and of `checked.*` by
`a_rightly_stated_table_gets_no_note`, `a_prototype_the_code_contradicts_is_said_at_each_call` and
`a_table_without_the_member_a_call_reads_names_none`.
