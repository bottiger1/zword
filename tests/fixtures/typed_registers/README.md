# typed_registers

`registers.cpp` built by `build.sh`: `registers.dll` with `registers.pdb` by MSVC 14.50 (cl.exe 19.50.35741, x64,
`/O2`) under Wine with msvc-wine, without the C runtime. Synthetic names only; it is never run.
SHA-256:

| File | SHA-256 |
|---|---|
| `registers.dll` | `b28b9a700a46847db87ed62aa75758797e852cd6b3ecfb8bb183d1ec732144db` |
| `registers.pdb` | `72063639478842f1bdbd073e8c3aac1939fb77e20c2839873dde99bae5e39aec` |

Local variables the optimiser keeps in registers, and names a text cannot say: read by
`tests/typed_registers.rs`.
