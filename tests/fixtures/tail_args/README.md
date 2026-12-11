# tail_args

Tail calls whose callee takes floating-point or stack arguments, or returns
floating point, for `tests/onecall.rs`. Built by `build.sh` with zig 0.17.1;
the build is reproducible. The callers are naked functions, so each body is
the jump a compiler emits for the C in the comment above it. None of the
images is ever run.

| File | From | SHA-256 |
|---|---|---|
| `targs.so` | `targs.c`, `zig cc -target x86_64-linux-gnu -O2 -fomit-frame-pointer`, stripped | `7b841a83be70941a9b4d39593f1c93d85f0892502cf531eece4ab96f04cb1e5a` |
| `targs_plt.so` | `targs.c` with `-DVIA_PLT` (default visibility: every call and jump to another function goes through the PLT), otherwise as `targs.so` | `2a05ef70afcee6e62ea75caabc043084b161f5b89cf8efa8c89f2a1fc37b9a08` |
| `targs.dll` | `targs.c`, `zig cc -target x86_64-windows-gnu -O2 -fomit-frame-pointer`, stripped | `ca5819f476b36749f90058e3137c4181b0928c270b302f8c68b903af0eb1cfd5` |

In `targs_plt.so` the functions are at fpass 0x1960, fcond 0x1970, fz 0x1980,
fzr 0x19a0, fsel 0x19b0, s7pass 0x19c0, s7last 0x19d0, s7touch 0x19e0, ibasic
0x1a00, s7frame 0x1a10 and passd 0x1a30.

| Function | ELF | PE | Code |
|---|---|---|---|
| `fpass` | 0x18d0 | 0x1800010c0 | `jmp td`: its double parameter handed on in XMM0 |
| `fcond` | 0x18e0 | 0x1800010d0 | `jg td`, else returns its double doubled |
| `fz` | 0x18f0 | 0x1800010e0 | `ja tf` (a float callee), else returns 0.0f |
| `fzr` | 0x1910 | 0x180001100 | the same, with the zero compared before `jb tf` and `ret` |
| `fsel` | 0x1920 | 0x180001110 | `je tfa`, `jmp tfb`: every exit a tail call to a float callee |
| `s7pass` | 0x1930 | 0x180001120 | `jg t7` with the stack arguments it received, else returns the last |
| `s7last` | 0x1940 | 0x180001130 | stores 9 in its last stack argument, `jmp t7` |
| `s7touch` | 0x1950 | 0x180001140 | calls through a pointer, then `jmp t7`: the argument registers are not known, so the call is `(?)` |
| `ibasic` | 0x1970 | 0x180001160 | `jg tg`, integers only |
| `s7frame` | 0x1980 | 0x180001170 | releases a frame, then `jmp t7` with the stack arguments it received |
| `passd` | 0x19a0 | 0x180001190 | `jg td`, else returns its double parameter unchanged in XMM0 |
| `s7pair` | | 0x1800011a0 | one 128-bit store writes stack arguments 5 and 6, `jmp t7` |
| `s7straddle` | | 0x1800011c0 | a 128-bit store at the home slot of r9 writes argument 5 with its upper half, `jmp t7` |
