# Microsoft x64 positions an XMM register and an integer register both claim

`positions.exe` is a stripped x86-64 PE built from the hand-written
`positions.s` by `build.sh` (zig 0.17.1, `zig cc -target x86_64-windows-gnu`,
LLD). The build is reproducible: 2,048 bytes, SHA-256
`6bd274cfc08c49562cdff5ce5c42a637a6fd11663f56bece29cfc0e71b16f2c3`. The
executable is never run.

Microsoft x64 passes the Nth argument in the Nth integer register or in XMM N.
Each caller below sets both registers of one position before a call, so the
call site alone does not say which one the callee takes.

| Caller | Callee | Position | What the callee reads |
| --- | --- | --- | --- |
| `0x140001080` | `0x140001030` | XMM1 loaded, RDX a value of the caller's | ECX, XMM1, R8: a float |
| `0x1400010c0` | `0x140001050` | XMM1 a temporary, RDX a value of the caller's | ECX, RDX, R8: an integer |
| `0x140001110` | through a pointer | as `0x140001080` | unknown: the position stays open |
| `0x140001150` | `0x140001070` | XMM0 a divisor, RCX the caller's entry value | RCX, XMM1: an integer |
