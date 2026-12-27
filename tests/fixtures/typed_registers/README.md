# typed_registers

`registers.cpp` built by `build.sh`: `registers.dll` with `registers.pdb` by MSVC 14.50 (cl.exe 19.50.35741, x64,
`/O2`) under Wine with msvc-wine, without the C runtime. Synthetic names only; it is never run.
SHA-256:

| File | SHA-256 |
|---|---|
| `registers.dll` | `dd488ac79a15e71c71910658b69900d7e9f164a94e88b56ecdc0b4c75430c51c` |
| `registers.pdb` | `66803a26f1194aaae90e016afd4c8f8e718dea8e3ba8873cfd9ff6c03bb44a09` |

Local variables the optimiser keeps in registers, and names a text cannot say: read by
`tests/typed_registers.rs`.
