# mxcsr_set

`csr.so` (x86-64 ELF) and `csr.dll` (x86-64 PE) are built by `build.sh`
from `csr.c` with zig 0.17.1 (`zig cc -O2`, no C library, stripped). The
build is reproducible. SHA-256:

- `csr.so`: `e6a8b4c5a5fe6a61cab9ec305bdbed528d3a2dccdb6c2b764a1db6c0cf712291`
- `csr.dll`: `79f71f0d3a66ea2185411db77197af7ecd74416c913b38912acc3e8aa812db33`

| ELF | PE | Function | What it has |
|---|---|---|---|
| 0x1370 | 0x180001000 | `toward_zero` | `stmxcsr`, `ldmxcsr` with round toward zero set, `cvtsd2ss`, then `ldmxcsr` of the saved value |
| 0x13a0 | 0x180001040 | `nearest` | `cvtsd2ss` alone |
