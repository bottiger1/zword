# typed_refs

`refs.cpp` built by `build.sh`: `refs.dll` with `refs.pdb` by MSVC 14.50 (cl.exe 19.50.35741, x64,
`/O2`) under Wine with msvc-wine, without the C runtime, and `refs.so` by g++ 13.3.0 (`-O2 -g`).
Synthetic names only; neither is ever run. SHA-256:

| File | SHA-256 |
|---|---|
| `refs.dll` | `1090aabd110ed336c8cb0d98f0183bdf725e0ac1a19596a467e3ef90da1f4f87` |
| `refs.pdb` | `4ea876813c7a6cc4b85db76f26b032d06594f171b21f58175cb5e6e56f1baed0` |
| `refs.so` | `02f11c9341e3c4145d93aa47fe651dfe183a8f0f63d993074e319559b14a6f58` |

References, whose names are the objects, and pointers a sum is tested or compared as a number of.
Read by the tests `a_reference_is_the_object` and `a_sum_that_is_a_number_is_computed_as_one`.
