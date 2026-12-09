# inline_mem

`mem.so` (x86-64 ELF) and `mem.dll` (x86-64 PE) are built by `build.sh`
from `mem.c` with zig 0.17.1 (`zig cc -O2 -fvisibility=hidden`, no runtime
libraries, stripped). Every function but `entry` is written in assembly:
the string instructions compilers inline for `memset` and `memcpy`. On PE
each function first saves rdi and rsi and moves its arguments into the
System V registers. SHA-256
`575d0910f9ebb92102aea0925d8200dffce1ace3cb71e6c86c3661623f21d45c`
(`mem.so`) and
`5fe2e8b49c80b19e22240823d15a259bb374e8917d476de9cd569119405f9c43`
(`mem.dll`). Neither is ever run.

| Function | ELF | PE | Code |
|---|---|---|---|
| `zero_block` | 0x1310 | 0x180001000 | `rep stosq` of 0, 0x20 elements, at the argument + 0x128 |
| `fill_bytes` | 0x1330 | 0x180001020 | `rep stosb` of the second argument, third argument bytes |
| `fill_ones` | 0x1340 | 0x180001040 | `rep stosq` of 0x0101010101010101, 4 elements |
| `fill_mixed` | 0x1360 | 0x180001060 | `rep stosq` of 0x1234 (bytes differ: not a `memset`) |
| `copy_words` | 0x1370 | 0x180001080 | `rep movsq`, the third argument elements |
| `copy_backward` | 0x1380 | 0x1800010a0 | `std`, `rep movsb`, `cld` (a backward copy: not a `memcpy`) |
| `zero_to_end` | 0x1390 | 0x1800010c0 | `rep stosq` of 0, 4 elements, returning RDI less RCX after it |
