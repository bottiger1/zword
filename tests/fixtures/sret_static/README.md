# sret_static

`sret.so` (x86-64 ELF) is built by `build.sh` from `sret.cpp` with zig 0.17.1
(`zig c++ -O2 -fvisibility=hidden`, no C++ library, symbols kept). The build
is reproducible. SHA-256:
`69b0f136f11413661396f31cd37fd3bf647ab47ec115208b3997a13792e00b4a`.

| Address | Function | What it has |
|---|---|---|
| 0x1840 | `Box::make(int)` (static, exported) | writes the result through `rdi` and returns it in `rax` |
| 0x1870 | `Box::build(int)` (static, hidden) | the same; its one call ignores `rax` |
| 0x1810 | `Box::get()` | reads the object through `rdi` |
| 0x1820 | `Box::add(long)` | reads and writes the object through `rdi` |
