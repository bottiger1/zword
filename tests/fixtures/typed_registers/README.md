# typed_registers

`registers.cpp` built by `build.sh`: `registers.dll` with `registers.pdb` by MSVC 14.50 (cl.exe 19.50.35741, x64,
`/O2`) under Wine with msvc-wine, without the C runtime. Synthetic names only; it is never run.
SHA-256:

| File | SHA-256 |
|---|---|
| `registers.dll` | `5c37e066481aa00ac1e323a1ca56497f474cf5e4d2097c111cef4d4251e221aa` |
| `registers.pdb` | `060721117ccae3ec3651f00748f116d2717542a7a0a745e7d6e755ac2a591f1c` |

Local variables the optimiser keeps in registers, and names a text cannot say: read by
`tests/typed_registers.rs`.
