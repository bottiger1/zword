# typed_registers

`registers.cpp` built by `build.sh`: `registers.dll` with `registers.pdb` by MSVC 14.50 (cl.exe 19.50.35741, x64,
`/O2`) under Wine with msvc-wine, without the C runtime. Synthetic names only; it is never run.
SHA-256:

| File | SHA-256 |
|---|---|
| `registers.dll` | `55e7b23a52185babfeadd720c8b9cb3a250def9af5d0096ead3f1bd61f05cfae` |
| `registers.pdb` | `e1f7227589111f4f40000269b82ed3c9f9108a7c04e7ab90c64a650f891f6507` |

Local variables the optimiser keeps in registers, and names a text cannot say: read by
`tests/typed_registers.rs`.
