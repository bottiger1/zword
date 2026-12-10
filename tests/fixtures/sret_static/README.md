# sret_static

`sret.so` (x86-64 ELF) is built by `build.sh` from `sret.cpp` with zig 0.17.1
(`zig c++ -O2 -fvisibility=hidden`, no C++ library, symbols kept). The build
is reproducible. SHA-256:
`88d4e7c0e4fd7f1fada9aec5872e812e1b38c957181a26da1a18fe92f82ff844`.

| Address | Function | What it has |
|---|---|---|
| 0x18c0 | `Box::make(int)` (static, exported) | writes the result through `rdi` and returns it in `rax` |
| 0x18f0 | `Box::build(int)` (static, hidden) | the same; its one call ignores `rax` |
| 0x1880 | `Box::get()` | reads the object through `rdi` |
| 0x1890 | `Box::add(long)` | reads and writes the object through `rdi` |
| 0x18b0 | `Box::fill(char*)` | reads the object through `rdi` and returns `rsi` |
