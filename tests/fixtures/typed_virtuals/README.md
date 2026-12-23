# typed_virtuals

`virtuals.cpp` built by `build.sh`: `virtuals.dll` with `virtuals.pdb` by MSVC 14.50 (cl.exe 19.50.35741,
x64, `/O2`) under Wine with msvc-wine, without the C runtime, and `virtuals.so` by g++ 13.3.0 (`-O2`) with
its DWARF. Synthetic names only; neither is ever run. SHA-256:

| File | SHA-256 |
|---|---|
| `virtuals.dll` | `e3de4d6ba27b15ff504d24f58e1d57b9fd2b4f929b274e23463978358523d72c` |
| `virtuals.pdb` | `d048eba4f5aa75784e81c8e000d86e491db14664278b29d1799c5b675d18e7bb` |
| `virtuals.so` | `94eb2e83818d7d14fd0199a9670da7743dfaaefb4330a24661c87da37681b8e9` |

Calls of virtual functions through pointers to classes: one table, a class that overrides, overloads,
two bases with tables, a base without one, a virtual base, a destructor, and a table no class has.
Read by the test `a_virtual_call_names_the_function_of_the_table`.
