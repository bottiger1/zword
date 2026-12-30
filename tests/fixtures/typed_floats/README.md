# typed_floats

`floats.cpp` built by `build.sh`: `floats.dll` with `floats.pdb` by MSVC 14.50 (cl.exe, x64, `/O2`)
under Wine with msvc-wine, without the C runtime, and `floats.so` by g++ 13 (`-O2`, DWARF).
Synthetic names only; neither is ever run. SHA-256:

| File | SHA-256 |
|---|---|
| `floats.dll` | `a3825ac2ed09a033e5d1ca2b779685994d89f9d57172b9f009157e4ea6b91f2f` |
| `floats.pdb` | `2a1f669a2aee14f3e3777f85cba7e273027be95717832aa127f89a607c6954c7` |
| `floats.so` | `2e10538723c1934562d190a5c121bbafcaf021a465d092d9156da2678c0481e0` |

Copies of `float` and `double` members of globals and of objects on the stack, and copies of 4 bytes
between members of other types. Read by `tests/typed_floats.rs`.
