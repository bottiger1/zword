# pushed_args

`pushed.so` (x86-64 ELF) is built by `build.sh` from `pushed.cpp` with zig
0.17.1 (`zig c++ -target x86_64-linux-gnu -O2 -fomit-frame-pointer`, no
standard library, stripped). The build is reproducible. SHA-256
`873f7dda833790eb095e79ca38f42c3b0810337a13ad7756b115504d281e82dd`.

Clang pushes the stack arguments of `eight` and of `Sink::eight` and
states their bytes in the unwind rows (`DW_CFA_GNU_args_size`), so the
unwinder enters a landing pad with the stack pointer the call leaves plus
those bytes.

| Address | Function | What it has |
|---|---|---|
| 0x18e0 | `pushed` | a guard at `rsp + 8`; the call at 0x191e pushes 16 bytes; its landing pad 0x193d destroys the guard from `rsp + 8` |
| 0x1960 | `mixed` | a guard at `rsp`; the landing pad 0x19ca is entered from the call at 0x199b (16 bytes pushed) and, through the pad 0x19c8, from the call at 0x19aa (none) |
| 0x19e0 | `virtual_only` | a guard at `rsp`; the landing pad 0x1a45 is entered only from the virtual call at 0x1a28, which pushes 24 bytes after `sub rsp,8` (32 bytes of arguments) |
