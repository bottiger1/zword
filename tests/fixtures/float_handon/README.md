# float_handon

Microsoft x64 calls through a pointer that hand on a position the caller
received, for `tests/onecall.rs`. Built by `build.sh` with zig 0.17.1; the
build is reproducible. The callers are naked functions, so each body is the
shape clang emits for the C in the comment above it. The image is never run.

| File | From | SHA-256 |
|---|---|---|
| `handon.dll` | `handon.c`, `zig cc -target x86_64-windows-gnu -O2 -fomit-frame-pointer`, stripped | `d7d64e7630d0cc54595877958eac040bf8acdbd4e84a16d4548d0064f15340fc` |

| Function | Address | Code |
|---|---|---|
| `fh_pass` | 0x180001000 | loads XMM1 and calls through `fh_pointer`; RCX and XMM0 still hold what it received |
| `fh_set` | 0x180001020 | the same after `mov ecx, 5` |
