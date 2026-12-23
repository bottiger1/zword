# typed_sums

`sums.cpp` built by `build.sh`: `sums.dll` with `sums.pdb` by MSVC 14.50 (cl.exe 19.50.35741, x64,
`/O2`) under Wine with msvc-wine, without the C runtime, and `sums.so` by g++ 13.3.0 (`-O2`) with its
DWARF. Synthetic names only; neither is ever run. SHA-256:

| File | SHA-256 |
|---|---|
| `sums.dll` | `947f4b3fa3297c66fc0db4bb51981dbb92f1558bba6e7f9718b78f13d435179e` |
| `sums.pdb` | `c7022ac388a1748f64ecb27aa1aa7e8390bcd4fed57d9f2cd6c8b391681439f2` |
| `sums.so` | `40a5c1726a4979ddb0f155089d8d1f7d436d9eef17b9bcceba61b8aaf4e93484` |

Members reached by an index the code scales itself: arrays of structures, arrays of arrays, rows
counted from 1, through parameters, globals and loaded pointers, and addresses two arrays may have.
Read by the test `a_computed_index_names_the_element`.
