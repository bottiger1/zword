# typed_results

`results.cpp` built by `build.sh`: `results.dll` with `results.pdb` by MSVC 14.50 (cl.exe 19.50.35741,
x64, `/O2`) under Wine with msvc-wine, without the C runtime, and `results.so` by g++ 13.3.0 (`-O2`) with
its DWARF. Synthetic names only; neither is ever run. SHA-256:

| File | SHA-256 |
|---|---|
| `results.dll` | `fe68bc47131bf49f413b0400e7e116e1db6af8dcb221ed8cc7f9e2640b990fed` |
| `results.pdb` | `7b65942c8d70af0e71b2c02e3612f0ff10bfa6e9087b8b4cf665438d0bc11841` |
| `results.so` | `7dc0aa77bdffe24122aa7f4de776f60b25863da3ff1ff5beba2060a5f6ccbdec` |

Functions that return a reference, and callers that read, write, step, compare and pass on what they
return. Read by the test `a_returned_reference_is_a_number_in_byte_arithmetic`.
