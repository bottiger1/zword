# handed_results

`results.so` is built by `build.sh` from `results.cpp` with g++ 13.3.0
(`-O2`, stripped). Its imports other than the C++ runtime's are not defined.

| Function | Address | What it has |
|---|---|---|
| `carried` | 0x990 | a handler that calls a function and takes a branch before it goes back to the body, which reads the result in `rax` |
| `carried_far` | 0xa00 | the same through three branches |
| `second` | 0xab0 | the body reads the second half of a result in `rdx`, where the handler leaves 5 |
| `copied` | 0xad0 | the body reads both halves of a result, the handler leaves a parameter and 0 |
| `floating` | 0xaf0 | the body reads a `double` in `xmm0`, the result of its own call or of the handler's |
| `cases` | 0xb30 | a handler with a jump table that is not resolved, whose cases write the register of a local variable |
