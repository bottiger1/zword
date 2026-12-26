# typed_alike

`alike.cpp` built by `build.sh`: `alike.dll` with `alike.pdb` by MSVC 14.50 (cl.exe, x64, `/O2`)
under Wine with msvc-wine, without the C runtime, and `alike.so` by g++ 13 (`-O2`, DWARF).
Synthetic names only; neither is ever run. SHA-256:

| File | SHA-256 |
|---|---|
| `alike.dll` | `d901b285a66dcaa8e7728e4c11f8a0261a7276806e2bc8885a515be524d8a090` |
| `alike.pdb` | `cac6c2f4a5465a9b5c5b074f89fe84a3918dd71765d1fce0245ca7dfca805b02` |
| `alike.so` | `6de3251b11cbfb77243ba29365b70ad284e775bfc511352393ab59b361432050` |

Types that look alike and have no name of their own, or one that says less than C++ knows, each with
a function of its own.
Read by the test `types_that_look_alike_keep_the_cast`.
