# typed_copied

`copied.cpp` built by `build.sh`: `copied.dll` with `copied.pdb` by MSVC 14.50 (cl.exe, x64,
`/O2`) under Wine with msvc-wine, without the C runtime, and `copied.so` by g++ 13 (`-O2`,
DWARF). Synthetic names only; neither is ever run. SHA-256:

| File | SHA-256 |
|---|---|
| `copied.dll` | `aecbda5bfcb0d04f8d5b33b14ca1e130289ffadc0bd3b7035550d61b1fd0a44f` |
| `copied.pdb` | `22058ba768e2fbb803bfa6dcbed1c6757eb9fbfc63f4c7a00c4991fd9a1d27c0` |
| `copied.so` | `6d8e42928fefd4386803b7249f1cf7a346a7d6b75e4e9511c7e99935f69ad6a0` |

Elements of arrays given to `memcpy`, `memmove`, `memcmp` and `memset`, and addresses that are of no
whole element or in memory that is `volatile` or read only. Read by the test
`an_address_a_copy_is_given_is_of_the_element_the_source_names`.
