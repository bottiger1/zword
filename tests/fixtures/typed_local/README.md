# typed_local

`local.cpp` built by `build.sh`: `local.dll` with `local.pdb` by MSVC 14.50 (cl.exe, x64, `/O2`)
under Wine with msvc-wine, without the C runtime, and `local.so` by g++ 13 (`-O2`, DWARF).
Synthetic names only; neither is ever run. SHA-256:

| File | SHA-256 |
|---|---|
| `local.dll` | `eb3c509010f2f29003f58c79ed6c32bf7ae008409fd2884fdb92df05a8b5957d` |
| `local.pdb` | `3fc46604858aad0b6679043d806dd71eb757dbae535092a9b70e2668f59551cc` |
| `local.so` | `12931efdefa1a9c8a1f458269918b6d6a88157227e4686f8010075324664cf36` |

Pointers read from members of variables in the frame that the debug information places there, one of
a union and a number among them, one stored there as a pointer to another type, and functions
returning nothing that leave values of several types in RAX one after another, with two where the
last value is read. Read by the tests `a_pointer_read_from_a_variable_in_the_frame_has_its_type`,
`a_pointer_kept_in_the_frame_as_another_keeps_its_type` and
`what_a_function_returning_nothing_leaves_in_rax_is_no_value_of_a_variable`.
