# typed_overloads

`overloads.cpp` built by `build.sh`: `overloads.dll` with `overloads.pdb` by MSVC 14.50 (cl.exe, x64, `/O2`)
under Wine with msvc-wine, without the C runtime, and `overloads.so` by g++ 13 (`-O2`, DWARF).
Synthetic names only; neither is ever run. SHA-256:

| File | SHA-256 |
|---|---|
| `overloads.dll` | `6807abbcb53bd11ca985c5c640a4e6598afd448870e3ef6a3460538e7546965e` |
| `overloads.pdb` | `4a487d9223b44df1e99192b8ba78700e371b85a8cab23be067e89847e4613dc4` |
| `overloads.so` | `2e5c0eba24397fd9cbb4fbb080cb427b03bb5d41c01cf983f04041161c011737` |

Objects given to reference parameters where the class of the object decides what C++ takes: members
of references (`a0` on), members of a base the class hides or has twice (`b0`, `c0` on), and
functions with an overload for the derived class (`d0`, `e0` on), which is called too, never
called, a template's, always inlined, or defined elsewhere.
Read by the test `an_object_of_a_derived_class_is_given_as_its_base`.
