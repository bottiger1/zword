# typed_numbers

`numbers.cpp` built by `build.sh`: `numbers.dll` with `numbers.pdb` by MSVC 14.50 (cl.exe 19.50.35741,
x64, `/O2`) under Wine with msvc-wine, without the C runtime, and `numbers.so` by g++ 13.3.0 (`-O2`)
with its DWARF. Synthetic names only; neither is ever run. SHA-256:

| File | SHA-256 |
|---|---|
| `numbers.dll` | `24c8961064c0276c19ed2e6c62e749f8b97dee09502eee8465fb90414906955e` |
| `numbers.pdb` | `b6d0d2dc0325a423aa97853bbe966b9af10362facd26c5f0bbe77c004bfa823f` |
| `numbers.so` | `c92163ca3eb2fc25288367cc295d3895ccd940ca6cc177129c57fa7d31b8bc61` |

Free, member and virtual functions of one name that take different numbers: C++ picks one by the
type of the argument, so a call of `pick(long long)` with an `int` member needs the conversion.
Read by the test `a_number_goes_to_the_function_of_a_name_the_code_calls`.
