# tail_args

Tail calls whose callee takes floating-point or stack arguments, or returns
floating point, for `tests/onecall.rs`. Built by `build.sh` with zig 0.17.1;
the build is reproducible. The callers are naked functions, so each body is
the jump a compiler emits for the C in the comment above it. None of the
images is ever run.

| File | From | SHA-256 |
|---|---|---|
| `targs.so` | `targs.c`, `zig cc -target x86_64-linux-gnu -O2 -fomit-frame-pointer`, stripped | `e867ac6d205d3a440ef6c39b3691c037bc4d74e1f6c5832656568625fe7504c1` |
| `targs.dll` | `targs.c`, `zig cc -target x86_64-windows-gnu -O2 -fomit-frame-pointer`, stripped | `00eebb37750408ac5b8ce5571199d054fcda19fd1e0d71a7e7b7d0c681498d35` |

| Function | ELF | PE | Code |
|---|---|---|---|
| `fpass` | 0x1890 | 0x1800010c0 | `jmp td`: its double parameter handed on in XMM0 |
| `fcond` | 0x18a0 | 0x1800010d0 | `jg td`, else returns its double doubled |
| `fz` | 0x18b0 | 0x1800010e0 | `ja tf` (a float callee), else returns 0.0f |
| `fzr` | 0x18d0 | 0x180001100 | the same, with the zero compared before `jb tf` and `ret` |
| `fsel` | 0x18e0 | 0x180001110 | `je tfa`, `jmp tfb`: every exit a tail call to a float callee |
| `s7pass` | 0x18f0 | 0x180001120 | `jg t7` with the stack arguments it received, else returns the last |
| `s7last` | 0x1900 | 0x180001130 | stores 9 in its last stack argument, `jmp t7` |
| `s7touch` | 0x1910 | 0x180001140 | calls through a pointer, then `jmp t7`: the argument registers are not known, so the call is `(?)` |
| `ibasic` | 0x1930 | 0x180001160 | `jg tg`, integers only |
| `s7frame` | 0x1940 | 0x180001170 | releases a frame, then `jmp t7` with the stack arguments it received |
