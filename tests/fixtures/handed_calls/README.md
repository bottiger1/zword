# handed_calls

`calls.so` is built by `build.sh` from `calls.cpp` with g++ 13.3.0 (`-O2`,
stripped). Its imports other than the C++ runtime's are not defined.

| Function | Address | What it has |
|---|---|---|
| `kept` | 0x8d0 | a value in `rcx` over a call of a local function that leaves `rcx` alone, in the body and in the handler |
| `halves` | 0x920 | the body reads both halves of a result in `rax` and `rdx`, of its own call or the handler's |
| `moved` | 0x960 | the second half, moved to `rbx` before the handler's last call |
| `real_halves` | 0x990 | two `double` results in `xmm0` and `xmm1` |
