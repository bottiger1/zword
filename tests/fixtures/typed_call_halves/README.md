# typed_call_halves

`halves.cpp` built by `build.sh`: `halves.dll` with `halves.pdb` by MSVC 14.50 (cl.exe, x64, `/O2`)
under Wine with msvc-wine, without the C runtime, and `halves.so` by g++ 13 (`-O2`, DWARF).
Synthetic names only; neither is ever run. SHA-256:

| File | SHA-256 |
|---|---|
| `halves.dll` | `e384b52b9e5df0a63d0520f1e2192144a95ef0db3d80961d1ca779ca4c954e1d` |
| `halves.pdb` | `7761a72904498f1333ec8efa99be9bf9746c44cb618ea8064dcbb300f8d26e1b` |
| `halves.so` | `6278022c7923f8869a45e6133cbf0a4192396da00f9aa44b1051e3a28e6e4093` |

Callers that keep the low 4 bytes of a `double` result, callers that keep a whole result, of the
fixture's own functions and of C library functions without types (`runtime.cpp`). Read by
`tests/typed_call_halves.rs`.
