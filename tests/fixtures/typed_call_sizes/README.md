# typed_call_sizes

`sizes.cpp` built by `build.sh`: `sizes.dll` with `sizes.pdb` by MSVC 14.50 (cl.exe, x64, `/O2`)
under Wine with msvc-wine, without the C runtime, and `sizes.so` by g++ 13 (`-O2`, DWARF).
Synthetic names only; neither is ever run. SHA-256:

| File | SHA-256 |
|---|---|
| `sizes.dll` | `a11bbf034382ba062262dbaa805ad821a99af55e14da42e0bc56d44847c9821a` |
| `sizes.pdb` | `892bffeb900cca27656de8daa25b981d9ad679ba22b5b795ba50423daff196b5` |
| `sizes.so` | `a9f84c8a8c30557ecb092b6156985fdce0f265d4d8a70cb2dad66e7472021b47` |

The first 4 and the first 8 bytes of what functions returning a `float`, a `double` and two `float`s leave
in XMM0, called by name, through a member and through a table. Read by `tests/typed_call_sizes.rs`.
