# typed_call_sizes

`sizes.cpp` built by `build.sh`: `sizes.dll` with `sizes.pdb` by MSVC 14.50 (cl.exe, x64, `/O2`)
under Wine with msvc-wine, without the C runtime, and `sizes.so` by g++ 13 (`-O2`, DWARF).
Synthetic names only; neither is ever run. SHA-256:

| File | SHA-256 |
|---|---|
| `sizes.dll` | `d6a82baca4db40679ebc3eff7b8debe6088dc9bcbca957addeae627081019e08` |
| `sizes.pdb` | `0e1be18b5bfc7b8a2223f3a1dd0a9cf4fbd0bded46e3e16d63b5add49cbbea7e` |
| `sizes.so` | `ae60ff04692a14a8b2f74562230cb2d6abfe2fe73bd59268abb5d2d382825d36` |

The first 4 and the first 8 bytes of what functions returning a `float`, a `double` and two `float`s leave
in XMM0, called by name, through a member and through a table, by a jump that chooses the callee, of C
library functions without types (`runtime.cpp` in the DLL) and through untyped addresses. Read by
`tests/typed_call_sizes.rs`.
