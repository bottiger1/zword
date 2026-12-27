# typed_number_results

`number_results.cpp` built by `build.sh`: `number_results.dll` with `number_results.pdb` by MSVC 14.50 (cl.exe 19.50.35741, x64,
`/O2`) under Wine with msvc-wine, without the C runtime, and
`number_results.so` by g++ 13.3.0 (`-O2`) with its
DWARF. Synthetic names only; neither is ever run. SHA-256:

| File | SHA-256 |
|---|---|
| `number_results.dll` | `b010cc6c6d5e25d6f059b6a7572186f15b1436a937be3a82ca2c96209a2b23d2` |
| `number_results.pdb` | `0d1eaf3ececfc87b66e41204b69fefb15a6cafcd730c8950fae02e4f96277220` |
| `number_results.so` | `2df2210203fe1ab93a8fcc461b39273aa3687bd9072b3931f1f3832fb21c9dfb` |

Functions that return a `char *`, an `int *` or a `float *`, plain and virtual, and such values in place of a
null pointer, with a sum of the conditional, a variable of two types and a number. Read by the test
`a_result_that_points_to_numbers_has_the_declared_type`.
