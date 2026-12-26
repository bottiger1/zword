# typed_caught

`caught.cpp` built by `build.sh`: `caught.dll` with `caught.pdb` by MSVC 14.50 (cl.exe 19.50.35741,
x64, `/O2 /EHs /MD`) under Wine with msvc-wine. Synthetic names only; it is never run. SHA-256:

| File | SHA-256 |
|---|---|
| `caught.dll` | `c9e0a2bec2ed180e70157082e8910faa68f60e6fa66eb29dddb61d1c08552b7a` |
| `caught.pdb` | `9472e1a567ea33717879fb9c5471e9745088705585dfee38be4b0d01b98b9d3d` |

Constants a `catch` changes, whose continuation names the register and not the
variable: read by `tests/typed_said.rs`.
