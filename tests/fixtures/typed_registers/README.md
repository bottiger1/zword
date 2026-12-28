# typed_registers

`registers.cpp` built by `build.sh`: `registers.dll` with `registers.pdb` by MSVC 14.50 (cl.exe 19.50.35741, x64,
`/O2`) under Wine with msvc-wine, without the C runtime. Synthetic names only; it is never run.
SHA-256:

| File | SHA-256 |
|---|---|
| `registers.dll` | `cca62f62208b20d5c66af8d278692abe2415792a396a6c1b673663dfbed65726` |
| `registers.pdb` | `55ffa99558e4b2e6699b711117caa6cc5c5bde2ff8ad378f7ad13eeaafd9bd79` |

Local variables the optimiser keeps in registers, and names a text cannot say: read by
`tests/typed_registers.rs`.
