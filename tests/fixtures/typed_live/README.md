# typed_live

`live.cpp` (`/O2`) built by `build.sh` with MSVC 14.50 (cl.exe 19.50.35741, x64) under Wine with
msvc-wine, without the C runtime, into `live.dll` with `live.pdb`. Synthetic names only; never run.
SHA-256:

| File | SHA-256 |
|---|---|
| `live.dll` | `dcce1a2aba15a3661edf5bc9cf8dcb16db16675f361b592604a57cf03ac851af` |
| `live.pdb` | `d39a5195b90a0ab99ea9ee076bd6dbeff45b9e2b77af7c73f905af5909a83e19` |

A tail call that passes the caller's own `float` on in XMM2 while R8 is not set and R9 holds a
number left over from the code before it.
