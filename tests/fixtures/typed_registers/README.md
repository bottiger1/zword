# typed_registers

`registers.cpp` built by `build.sh`: `registers.dll` with `registers.pdb` by MSVC 14.50 (cl.exe 19.50.35741, x64,
`/O2`) under Wine with msvc-wine, without the C runtime. Synthetic names only; it is never run.
SHA-256:

| File | SHA-256 |
|---|---|
| `registers.dll` | `bcba8cf168af5d6b4a132397aa6e7adf3bf82afa982ac6209285926b8bd8d1c7` |
| `registers.pdb` | `9335effe1b5801590a7b9d339a55750e749b4b7e0627f1f1a8ff359af680e5e8` |

Local variables the optimiser keeps in registers, and names a text cannot say: read by
`tests/typed_registers.rs`.
