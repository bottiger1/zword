# inline_cmp

`cmp.so` (x86-64 ELF) and `cmp.dll` (x86-64 PE) are built by `build.sh`
from `cmp.c` with zig 0.17.1 (`zig cc -O2 -fvisibility=hidden`, no runtime
libraries, stripped). Every function but `entry` is written in assembly:
the string instructions compilers inline for `memcmp` and `memset`. On PE
each function first saves rdi and rsi and moves its arguments into the
System V registers. SHA-256 `321fa578dd85904c6f1c93de457a62b0fb63228091269f0774ad3c0e1f955ecf` (`cmp.so`) and `22c520ded01e14e29583dcf4fac9eeee8e2ecc1fea1886776d673c148b228fed` (`cmp.dll`).
Neither is ever run.

| Function | ELF | PE | Code |
|---|---|---|---|
| `order` | 0x1310 | 0x180001000 | `repz cmpsb` of 11 bytes, then `seta` less `setb`: the sign of `memcmp` |
| `same` | 0x1330 | 0x180001030 | `repz cmpsb` of 5 bytes, then `sete` |
| `left` | 0x1350 | 0x180001060 | `repz cmpsb` of 7 bytes returning RCX after it (not a `memcmp`) |
| `zero_counted` | 0x1360 | 0x180001080 | `rep stosq` of 0, the count loaded from the second argument, returning RCX after it times itself |
