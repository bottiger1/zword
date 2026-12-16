# float_handon

Microsoft x64 calls through a pointer that hand on a position the caller
received, and controls where the caller set the position, for
`tests/onecall.rs`. Built by `build.sh` with zig 0.17.1; the
build is reproducible. The callers are naked functions, so each body is the
shape clang emits for the C in the comment above it. The image is never run.

| File | From | SHA-256 |
|---|---|---|
| `handon.dll` | `handon.c`, `zig cc -target x86_64-windows-gnu -O2 -fomit-frame-pointer`, stripped | `dfa86e206cb4bb0db8e71e3594e7c929ed07d3a85d8a2c69386f8e2d564be723` |

| Function | Address | Code |
|---|---|---|
| `fh_pass` | 0x180001000 | loads XMM1 and calls through `fh_pointer`; RCX and XMM0 still hold what it received |
| `fh_set` | 0x180001020 | the same after `mov ecx, 5` |
| `fh_helper` | 0x180001040 | an image function that reads ECX and writes no argument register |
| `fh_kept` | 0x180001050 | `mov ecx, 5`, calls `fh_helper`, then calls through `fh_pointer` with RCX left in place |
| `fh_join` | 0x180001070 | RCX its entry value on one path, `lea ecx, [rax + rax*2]` on the other, then the call through `fh_pointer` |
| `fh_this` | 0x180001090 | the object in its second parameter, kept in RBX across a call to `fh_helper`, then `mov rcx, rbx` and a call through the object's table |
