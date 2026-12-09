# cxx_calls

`calls.so` is built by `build.sh` from `calls.cpp` with zig 0.17.1
(`zig c++ -target x86_64-linux-gnu -O2 -shared -fPIC -fno-inline`, no
standard library, stripped). The build is reproducible. SHA-256
`e307f9abf2a2985b1831aa6f55d1ab3c47a06dd8fb7f5cb7ad49ced425093e6d`.

Every function is exported, so the calls between them stay interposable:
they go through PLT entries whose `R_X86_64_JUMP_SLOT` relocations bind
symbols the object defines itself (no import rows).

| Function | Address | What it calls |
|---|---|---|
| `drop` | 0x1b60 | tail jump to the destructor with its own `rdi` |
| `forward_walk` | 0x1b70 | tail jump to a non-const member with its own registers |
| `forward_rest` | 0x1b80 | tail jump to a const member with its own registers |
| `counts` | 0x1b90 | a static member, twice |
| `assign` | 0x1bc0 | tail jump to `operator=` with its own registers |
| `trio_sum` | 0x1bd0 | a function returning a 24-byte structure (hidden result pointer) |
| `plains` | 0x1c00 | a top-level function, twice |
| `picks` | 0x1c40 | a function template instance, twice |
| `build` | 0x1c70 | constructor, `operator=` and destructor of a local |

The PLT entry of `zoo::Animal::walk` is at 0x1cd0.
