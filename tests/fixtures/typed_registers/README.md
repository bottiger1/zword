# typed_registers

`registers.cpp` and `turns.cpp` built by `build.sh`: a DLL with its PDB each, by MSVC 14.50 (cl.exe 19.50.35741, x64,
`/O2`) under Wine with msvc-wine, without the C runtime. Synthetic names only; they are never run.
SHA-256:

| File | SHA-256 |
|---|---|
| `registers.dll` | `eb9d61cf9f6099cc9b9a8672c2ed2b290434ec839db36a8fc11e48bd4fbb1084` |
| `registers.pdb` | `59d7704d19c6dcfb2b924b9450246e85869b8543916cdc80d6732af7c658b7a8` |
| `turns.dll` | `24a2c84243a20c057eacb8d13c4e38f22eaadc5481525e5d7c4fa36e427fdfad` |
| `turns.pdb` | `c539dbbb8e1bbb0f0b6bff7bc7d855ac808a925c6c725f0aed15b5c71ec5fbfd` |

Local variables the optimiser keeps in registers, and names a text cannot say: read by
`tests/typed_registers.rs`.
