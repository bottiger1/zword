# typed_local

`local.cpp` built by `build.sh`: `local.dll` with `local.pdb` by MSVC 14.50 (cl.exe, x64, `/O2`)
under Wine with msvc-wine, without the C runtime, and `local.so` by g++ 13 (`-O2`, DWARF).
Synthetic names only; neither is ever run. SHA-256:

| File | SHA-256 |
|---|---|
| `local.dll` | `631d63d8e65b362e5235d8cfd1b27b09bedb98e5f276bc01e262bc5ec4f41b3f` |
| `local.pdb` | `6a043d33c3421760969530305ee8d8b4713f023c20e1a76d912c01a8d8f5d381` |
| `local.so` | `3ee16f553ab6090aa6ca50c81ce706f0e405eee67c7710f31ee7c3e304808376` |

Pointers read from members of variables in the frame that the debug information places there, one of
a union and a number among them, objects without a name that the compiler puts in the place of such
a variable, and functions returning nothing that leave values of several types in RAX one after
another, with two where the last value is read. Read by the tests
`a_pointer_read_from_a_variable_in_the_frame_has_its_type`,
`an_object_in_the_place_of_a_variable_has_not_the_type_of_its_members`,
`values_without_a_line_to_be_declared_in_stay_one_variable` and
`what_a_function_returning_nothing_leaves_in_rax_is_no_value_of_a_variable`.
