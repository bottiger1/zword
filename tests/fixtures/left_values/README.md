# left_values

`left.cpp` built by `build.sh`: `left_O0.so` and `left_O2.so` by g++ 13.3, `left_Od.dll` and `left_O2.dll`
with `left_O2.pdb` by MSVC 14.50 (cl.exe 19.50.35741, x64) under Wine with msvc-wine, without the C runtime.
Synthetic names only; the images are never run. SHA-256:

| File | SHA-256 |
|---|---|
| `left_O0.so` | `7548bece2988eabe6fdad10a162e7762fde0176529a0dcf6be667a382016967f` |
| `left_O2.so` | `98113bd9e4b051d72b6730719cfc09ec1c2b10dafb9b7b54e1871fc69bc95a04` |
| `left_Od.dll` | `f791ef0065c5239ae4df15d880d1dcc1ccdff48c085f92029546463b20a44846` |
| `left_O2.dll` | `96c0429cefd21e74a6d9fbe240142ace6be7709a6c360a84fbfda8202ab311bc` |
| `left_O2.pdb` | `30b3d94452a7034e024e603d0d54a012f6e38293aa492a785753bd78aeab78cd` |

What registers merely happen to hold: the address of a `switch`'s table, results nobody asked for, arguments
of the call before. Beside each pattern is a near miss where the value is real. Read by the tests of
`tests/leftover_arguments.rs` that name this directory and by
`a_function_without_parameters_is_passed_what_the_caller_sets_for_it`.
