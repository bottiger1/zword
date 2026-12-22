# typed_byref

`byref.cpp` built by `build.sh`: `byref.dll` with `byref.pdb` by MSVC 14.50 (cl.exe 19.50.35741,
x64, `/O2`) under Wine with msvc-wine, without the C runtime (`Kept`'s constructors and destructor
are left unresolved), and `byref.so` by g++ 13.3.0 (`-O2 -g`). Synthetic names only; neither is
ever run. SHA-256:

| File | SHA-256 |
|---|---|
| `byref.dll` | `a82501a66ced15d3dd90484b1cb15aa8dd8334139fee3035340d148d12a38462` |
| `byref.pdb` | `e227c59ac7c20ceca5dea7a347fbb38a9d065e5f3de169ff09aab47aab891535` |
| `byref.so` | `72c6aa70e189a13dc6738a93df2005c8fc90e4031f3aae04d8bd2d2113dc945e` |

Structures returned in memory and structures passed by reference, which the prototype declares as
the structure and the code reads through the address; and four-byte moves of `float` elements.
