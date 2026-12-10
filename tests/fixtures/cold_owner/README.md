# cold_owner

`owner.so` (x86-64 ELF) is assembled by `build.sh` from `owner.s` with zig
0.17.1 (stripped). The build is reproducible. SHA-256
`6b7965efab278a4717c4bb51ac31bf02bdebf1044fe9c549d5ab85691ff5127e`.

| Address | Function | What it is |
|---|---|---|
| 0x136c | `owner` | enters its cold part with a short `jne` |
| 0x1378 | part of `owner` | its FDE starts with `def_cfa rbp+16`; its own call-site table sends the call at 0x1378 to the landing pad 0x1384 |
| 0x138c | `decoy` | `movabs rax, imm64` whose immediate starts with the bytes of a `jmp rel32` to 0x1378 |
