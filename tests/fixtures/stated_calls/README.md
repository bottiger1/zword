# stated_calls

`calls.cpp`, `names.cpp` and `pure.cpp` built by `build.sh`: the DLLs by MSVC 14.50 (cl.exe 19.50.35741, x64,
`/O2 /GR`) under Wine with msvc-wine, without the C runtime, and the `.so` files by g++ 13.3.0 (`-O2`), stripped. None
has debug information; all have run-time type information. Synthetic names only; none is ever run. SHA-256:

| File | SHA-256 |
|---|---|
| `calls.dll` | `f2c1e607bd3b75a82ad269fa6635508c243a7f20b9358967279b8ed7a3fb35bf` |
| `calls.so` | `19d268b2e2637045b12a8811cae19ed5c65c0b31a8d6d4110d1eb2c5ffbeddc9` |
| `names.dll` | `ebfb62b2532c15bae539bae441638c6f38bc70e7dcda04c5309a2b43ed6a9a4e` |
| `names.so` | `eb270e3eeb3662a42ef030b3a2135ce21d8edfc55ae6812cc16ce16f1a4c83c8` |
| `pure.dll` | `e75ba82e4e7a3a47181d108a5e79b7f7117a6aca14c951295e647fe1760a3a5c` |
| `pure.so` | `b65fa7f24e0b435ad8bd162578742d4f924f3f2c6538c4f1b520021be23cdd02` |

`calls`: virtual calls of a class with pure functions, and calls whose function a user states: through a pointer, in a
part of a function that stands apart from it (`spread` from MSVC, `rarely` from g++), and of an import. Read by
`the_routine_in_pure_slots_names_no_virtual_call`, `a_stated_target_yields_to_what_the_image_says` and
`a_class_is_stated_step_by_step`.

`names`: functions of a class that do not return, a pointer used for two widths, and calls that end a function. Read by
`a_function_that_does_not_return_keeps_the_name_a_user_gave_it`, `a_name_changes_nothing_else_in_the_text` and
`a_jump_at_the_end_does_not_say_what_the_callee_returns`.

`pure`: the routine of pure functions as the runtimes of both compilers write it. Read by
`a_function_that_does_not_return_keeps_the_name_a_user_gave_it`.
