# vector_tail

`tail.so` (x86-64 ELF) and `tail.dll` (x86-64 PE) are built by `build.sh`
from `tail.c` with zig 0.17.1 (`zig cc -O2 -fno-math-errno`, no runtime
libraries, stripped). SHA-256
`6c32aceb21d7beb99b3b157f13009e9cc8840511d99a466c0a0cf13737068820`
(`tail.so`) and
`b104a0af7c4418630fc73be5c4e3f1c4526a3191fad1a8a6b19256c64224b93a`
(`tail.dll`). Neither is ever run.

| Function | ELF | PE | Code |
|---|---|---|---|
| `triple` | 0x13c0 | 0x180001000 | returns a float |
| `scale` | 0x13d0 | 0x180001010 | returns a vector, or jumps to `triple` |
| `sum` | 0x13f0 | 0x180001030 | reads the upper lanes of `scale`'s result |
| `entry` | 0x1410 | 0x180001060 | exported (ELF), the image entry (PE) |
