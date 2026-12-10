# route_i386

`strings.dll` (x86 PE) is built by `build.sh` from `strings.c` with zig
0.17.1 (`zig cc -O2`, no runtime libraries). `greet` (0x10001060) passes
three string literals: `"runtime error %d\n"` (0x10002000) to the stdcall
`note` (0x10001040), and `"hello %d\n"` (0x10002012) and `"bye\n"`
(0x1000201c) to the cdecl `say` (0x10001000).

A sweep row of `greet` and a one-call decompile of it must print the same
text, with the literals.
