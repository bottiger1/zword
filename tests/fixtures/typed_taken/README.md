# typed_taken

`taken.cpp` built by `build.sh`: `taken.dll` with `taken.pdb` by MSVC 14.50 (cl.exe, x64, `/O2`)
under Wine with msvc-wine, without the C runtime, and `taken.so` by g++ 13 (`-O2`, DWARF).
Synthetic names only; neither is ever run. SHA-256:

| File | SHA-256 |
|---|---|
| `taken.dll` | `a4b531ed320f8dc0d72419084d246645ec09b87f4736bbd2bcaa580350ef88dc` |
| `taken.pdb` | `4cdbc78ebe85d5129a093ab4eb09f6ef7eacd22f38baf3e9e2255707f5dd8b76` |
| `taken.so` | `263632acc6d01c52a1fa2e82824ec51dd7104550bbddd0f6a40ab09f68c8cb8e` |

Integers given to virtual functions: of the parameter's type, another width or sign, to one of two
functions of a name, and to a function with variable arguments.
Read by the test `an_integer_goes_to_a_virtual_function_as_it_is_declared`.
