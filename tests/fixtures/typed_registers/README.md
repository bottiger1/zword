# typed_registers

`registers.cpp` built by `build.sh`: `registers.dll` with `registers.pdb` by MSVC 14.50 (cl.exe 19.50.35741, x64,
`/O2`) under Wine with msvc-wine, without the C runtime. Synthetic names only; it is never run.
SHA-256:

| File | SHA-256 |
|---|---|
| `registers.dll` | `6673143942520533be16e64544cf2d175e5c4ba268b7292928143b3ba3c54bbd` |
| `registers.pdb` | `6407bd152176f016593c1cf4f83f6bf24d02e4125b37980b5a9c7d5cc47b2715` |

Local variables the optimiser keeps in registers, and names a text cannot say: read by
`tests/typed_registers.rs`.
