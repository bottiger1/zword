# readable

`readable.so` (x86-64 ELF) and `readable.dll` (x86-64 PE) are built by
`build.sh` from `readable.c` with zig 0.17.1 (`zig cc -O2
-fvisibility=hidden`, no runtime libraries, stripped). Every function but
`entry` is written in assembly, so its code does not depend on the
compiler. SHA-256
`bd19f6e9579cf1a79dcc609cc5350003467831773315623d917aa22a78d990c0`
(`readable.so`) and
`e249559eb388a0a0657c25e2e09e482f9eff0df8b647fa68fb71210f917e4a6d`
(`readable.dll`). Neither is ever run.

They exercise the `--readable` view: text whose default rendering is the
exact one where a likelier one exists.

| Function | ELF | PE | Code |
|---|---|---|---|
| `differ` | 0x13a0 | 0x180001000 | UCOMISS and SETNE without a parity test |
| `precise_equal` | 0x13b0 | 0x180001010 | UCOMISS, JP and JNE: the image's compares are not all fast floating-point ones |
| `release` | 0x13c0 | 0x180001020 | returns when the object is null, else jumps through its vtable |
| `counted` | 0x13d0 | 0x180001030 | returns a field on one path and leaves RAX as it was on the other |
| `entry` | 0x13e0 | 0x180001040 | returns one of their addresses; exported (ELF), the image entry (PE) |
