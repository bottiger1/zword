# typed_strides

`strides.cpp` built by `build.sh`: `strides.dll` with `strides.pdb` by MSVC 14.50 (cl.exe, x64,
`/O2`) under Wine with msvc-wine, without the C runtime, and `strides.so` by g++ 13 (`-O2`,
DWARF). Synthetic names only; neither is ever run. SHA-256:

| File | SHA-256 |
|---|---|
| `strides.dll` | `e774c85a314f761b0d8837edc50343776029ec935abbf7f5262608194e182dd5` |
| `strides.pdb` | `d2f9a5a98e8081386e4c6f7c97cd2ce16ade54dbd15753278ea286ea3f93b13a` |
| `strides.so` | `fde27ebab12740b19203b3a2aae4e0c39cfabc7bcc8227395017f5f56407e259` |

Calls with 18, 20 and 24 arguments, an array of a class kept in a member of the type of its first
base, and a square root of the lowest lane of what a call returned. Read by tests in
`tests/types.rs`.
