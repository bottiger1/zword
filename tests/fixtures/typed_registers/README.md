# typed_registers

`registers.cpp` built by `build.sh`: `registers.dll` with `registers.pdb` by MSVC 14.50 (cl.exe 19.50.35741, x64,
`/O2`) under Wine with msvc-wine, without the C runtime. Synthetic names only; it is never run.
SHA-256:

| File | SHA-256 |
|---|---|
| `registers.dll` | `eb9d61cf9f6099cc9b9a8672c2ed2b290434ec839db36a8fc11e48bd4fbb1084` |
| `registers.pdb` | `59d7704d19c6dcfb2b924b9450246e85869b8543916cdc80d6732af7c658b7a8` |

Local variables the optimiser keeps in registers, and names a text cannot say: read by
`tests/typed_registers.rs`.
