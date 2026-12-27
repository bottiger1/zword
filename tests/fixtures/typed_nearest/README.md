# typed_nearest

`nearest.cpp` built by `build.sh`: `nearest.dll` with `nearest.pdb` by MSVC 14.50 (cl.exe, x64, `/O2`)
under Wine with msvc-wine, without the C runtime, and `nearest.so` by g++ 13 (`-O2`, DWARF).
Synthetic names only; neither is ever run. SHA-256:

| File | SHA-256 |
|---|---|
| `nearest.dll` | `a9536140ef115560f52039d369d67571c483f47b2f8119ef3a192cf6d8d28676` |
| `nearest.pdb` | `3c62675980a068df66d43cc0fd2fd0bbf1123515c95c0333e4e92423867f4f5d` |
| `nearest.so` | `54718a592c9db3bb11b5169fcb7f0157685d19585e00c18437bdecf11c4de938` |

Pointers given to one of several functions of a name: to the class of the argument, a base, `const`,
`void *`, two bases of which none is nearer, and functions of another number of parameters.
Read by the test `a_pointer_is_given_to_the_function_the_code_calls`.
