# typed_registers

`registers.cpp` built by `build.sh`: `registers.dll` with `registers.pdb` by MSVC 14.50 (cl.exe 19.50.35741, x64,
`/O2`) under Wine with msvc-wine, without the C runtime. Synthetic names only; it is never run.
SHA-256:

| File | SHA-256 |
|---|---|
| `registers.dll` | `ad21321fe2257a8084d2746ce8ba8c3c5019c6a809649cd83d30b19d29ed0500` |
| `registers.pdb` | `c554dcdecd6a77dd82ec9072e469b9a6b341c04365cbf912cbdc7d63bae36350` |

Local variables the optimiser keeps in registers, and names a text cannot say: read by
`tests/typed_registers.rs`.
