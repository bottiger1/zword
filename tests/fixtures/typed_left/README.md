# typed_left

`left.cpp` built by `build.sh`: `left.dll` with `left.pdb` by MSVC 14.50 (cl.exe, x64, `/O2`)
under Wine with msvc-wine, without the C runtime, and `left.so` by g++ 13 (`-O2`, DWARF).
Synthetic names only; neither is ever run. SHA-256:

| File | SHA-256 |
|---|---|
| `left.dll` | `a0d46408efa7965cb7c62eb31a0edc91302cf1cea58306f9b157340c0c6e767a` |
| `left.pdb` | `9f914d660e705aa0324d4837fb807c1d4d9f408a74020a676feb7c51ab3f66e0` |
| `left.so` | `874015bf5aebc48570965ac81fc7396c531e150cbacf431fcc12a0c0f966a64a` |

Functions returning nothing that leave values of several types in RAX one after another, with two
where the last value is read, and one (`/O1`) where a variable for each value has no line to be
declared in. Read by the tests
`what_a_function_returning_nothing_leaves_in_rax_is_no_value_of_a_variable` and
`values_without_a_line_to_be_declared_in_stay_one_variable`.
