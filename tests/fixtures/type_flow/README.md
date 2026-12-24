# type_flow

`dogs.so` (x86-64 ELF, linked against glibc) and `dogs.dll` (x86-64 PE,
linked against the MinGW runtime) are built by `build.sh` from `dogs.c` with
zig 0.17.1 (`zig cc -O2`, no unrolling or vectorising, no builtins, no
sanitizers, stripped). Neither is ever run. The internal functions are
`static` and never inlined, so the image enters them only through direct
calls; only `run` is exported. SHA-256:

| File | SHA-256 |
|---|---|
| `dogs.so` | `a881f06be56b53629692eb8259957ae777585342c12b50596d5dfde789ae914b` |
| `dogs.dll` | `55d8182ed59ddada9173e27da3919c58ed8e5de9f507cbbef7820e21d485a38e` |

| Function | ELF | PE | What a type on `feed`'s parameter gives |
|---|---|---|---|
| `make_dog` | 0x1610 | 0x180001180 | nothing: the one caller that keeps its result (`adopt`) takes it as one, but its own uses come before the `return` |
| `feed` | 0x15e0 | 0x180001150 | the declared parameter; the `next` member it loads |
| `pet` | 0x1600 | 0x180001170 | nothing: `adopt` passes it one, but `groom` does not call `feed` on the way without a loop |
| `feed_all` | 0x14d0 | 0x180001050 | the element it loads and passes to `feed` |
| `adopt` | 0x1570 | 0x1800010e0 | the result of `make_dog` it passes to `feed` |
| `walk` | 0x15b0 | 0x180001120 | nothing (its caller passes a loaded member) |
| `groom` | 0x1520 | 0x1800010a0 | its parameter, passed to `feed`, after that call |
| `run` | 0x1480 | 0x180001000 | nothing |
