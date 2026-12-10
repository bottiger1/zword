# pushed_args

`pushed.so` (x86-64 ELF) is built by `build.sh` from `pushed.cpp` with zig
0.17.1 (`zig c++ -target x86_64-linux-gnu -O2 -fomit-frame-pointer`, no
standard library, stripped). The build is reproducible. SHA-256
`a638807cbe1632e662a4b2aed8b217be986ee5209244d6aaa1446699e1f4060b`.

Clang pushes the two stack arguments of `eight` and states them in the
unwind rows (`DW_CFA_GNU_args_size: 16`), so the unwinder enters a landing
pad with the stack pointer the call leaves plus 16.

| Address | Function | What it has |
|---|---|---|
| 0x1850 | `pushed` | a guard at `rsp + 8`; the call at 0x188e pushes 16 bytes; its landing pad 0x18ad destroys the guard from `rsp + 8` |
| 0x18d0 | `mixed` | a guard at `rsp`; the landing pad 0x193a is entered from the call at 0x190b (16 bytes pushed) and, through the pad 0x1938, from the call at 0x191a (none) |
