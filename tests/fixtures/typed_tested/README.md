# typed_tested

`tested.cpp` built by `build.sh`: `tested.dll` with `tested.pdb` by MSVC 14.50 (cl.exe 19.50.35741, x64,
`/O1`) under Wine with msvc-wine, without the C runtime, and `tested.so` by g++ 13.3.0 (`-O2`) with its
DWARF. Synthetic names only; neither is ever run. SHA-256:

| File | SHA-256 |
|---|---|
| `tested.dll` | `99abf5d2dbd04377e99d5de20357b555c43de95e6a7bf377a066c62ae2927adb` |
| `tested.pdb` | `25f25585b037eb743472d09db2b67dede517ba91ed3567c998e6ee0708eb8cdc` |
| `tested.so` | `376e7b685afd37755a23efb6c281474b4a9bfc27669bf5e4143a2bf0dc1a9e3c` |

Loads and divisions made only to test something, where the ways of the test differ in an argument alone that the
callee does not read. Read by the test `an_access_made_only_for_a_test_stays`.
