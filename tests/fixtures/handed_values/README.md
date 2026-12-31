# handed_values

`handed.so` is built by `build.sh` from `handed.cpp` with g++ 13.3.0
(`-O2`, no standard library, stripped). Its imports are not defined.

| Function | Address | What it has |
|---|---|---|
| `renewed` | 0x6a0 | a handler that puts a new value into the register of a local variable; a cleanup and the return read it |
| `twice` | 0x6f0 | the same, read by a second handler |
| `parameter` | 0x740 | the same with a parameter |
| `again` | 0x790 | a handler that goes back to the top of a loop |
| `between` | 0x7d0 | a handler that writes nothing, entered from calls between which the body changes the register |
| `bypassed` | 0x820 | a sum computed behind the first call that throws, and computed again where the handler goes on |
| `same` | 0x870 | a handler that leaves the registers the body reads as they were |
