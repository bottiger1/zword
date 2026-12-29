# typed_arguments

`arguments.cpp` and `chkstk.asm` (the stack probe a frame of a computed size calls) built by `build.sh`: `arguments.dll` with `arguments.pdb` by MSVC 14.50 (cl.exe 19.50.35741, x64,
`/O2`) under Wine with msvc-wine, without the C runtime. Synthetic names only; it is never run.
SHA-256:

| File | SHA-256 |
|---|---|
| `arguments.dll` | `14ceff47855ce9d6d9c9ceadb09dbb1da71a7dd455d220d0c4311037fc48374a` |
| `arguments.pdb` | `c99b4e01896c9b1e00cc08acaf2db67fb4b85b2f92824dd4d4ca44ea2fcb9f75` |

Parameters that arrive on the stack, in functions that use their slots for something else later, or that add an
index to an address of the frame: read by
`tests/typed_frames.rs`.
