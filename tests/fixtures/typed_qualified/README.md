# typed_qualified

`qualified.cpp` built by `build.sh`: `qualified.dll` with `qualified.pdb` by MSVC 14.50 (cl.exe, x64, `/O2`)
under Wine with msvc-wine, without the C runtime, and `qualified.so` by g++ 13 (`-O2`, DWARF).
Synthetic names only; neither is ever run. SHA-256:

| File | SHA-256 |
|---|---|
| `qualified.dll` | `bb9a688caf8957106c7cea07b49e8958e82ea452d6c75acb764d53f4cbff7e72` |
| `qualified.pdb` | `1266b7e1d24a582cf13dad525fa2d289d556dd412f73fb6c013ce0081689e340` |
| `qualified.so` | `e35f820f87cdd474fb794d286662be1517a8999a5ae13c2881d96c0e8bdd4dca` |

References to `const`, `volatile` and plain objects, each with an overload that takes the other kind:
members that are `const` or `mutable`, elements, results, templates and typedefs.
Read by the test `an_object_is_given_bare_only_as_what_the_parameter_refers_to`.
