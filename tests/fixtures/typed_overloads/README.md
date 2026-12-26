# typed_overloads

`overloads.cpp` built by `build.sh`: `overloads.dll` with `overloads.pdb` by MSVC 14.50 (cl.exe, x64, `/O2`)
under Wine with msvc-wine, without the C runtime, and `overloads.so` by g++ 13 (`-O2`, DWARF).
Synthetic names only; neither is ever run. SHA-256:

| File | SHA-256 |
|---|---|
| `overloads.dll` | `6807abbcb53bd11ca985c5c640a4e6598afd448870e3ef6a3460538e7546965e` |
| `overloads.pdb` | `7c2154c0afba7a2a758e0e3d3a14496eb39983c6ad907c19d3391b6cc121be54` |
| `overloads.so` | `758b6ad279ad7034035ac09787f8105ebfcc28b00846460958d8561690c29e09` |

Objects given to reference parameters where the class of the object decides what C++ takes: members
of references (`a0` on), members of a base the class hides or has twice (`b0`, `c0` on), and
functions with an overload for the derived class (`d0`, `e0` on), which is called too, never
called, a template's, always inlined, or defined elsewhere.
Read by the test `an_object_of_a_derived_class_is_given_as_its_base`.
