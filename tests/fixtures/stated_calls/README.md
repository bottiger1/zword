# stated_calls

`calls.cpp` built by `build.sh`: `calls.dll` by MSVC 14.50 (cl.exe 19.50.35741, x64, `/O2 /GR`) under Wine with
msvc-wine, without the C runtime, and `calls.so` by g++ 13.3.0 (`-O2`), stripped. Neither has debug information; both
have run-time type information. Synthetic names only; none is ever run. SHA-256:

| File | SHA-256 |
|---|---|
| `calls.dll` | `f2c1e607bd3b75a82ad269fa6635508c243a7f20b9358967279b8ed7a3fb35bf` |
| `calls.so` | `19d268b2e2637045b12a8811cae19ed5c65c0b31a8d6d4110d1eb2c5ffbeddc9` |

Virtual calls of a class with pure functions, and calls whose function a user states: through a pointer, in a part of
a function that stands apart from it (`spread` from MSVC, `rarely` from g++), and of an import. Read by the tests
`the_routine_in_pure_slots_names_no_virtual_call`, `a_stated_target_yields_to_what_the_image_says` and
`a_class_is_stated_step_by_step`.
