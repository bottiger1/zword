# class_speculate

`speculate.debug` (x86-64 ELF) and `speculate.so` (the same build, stripped
but for its `_ZTV` vtable symbols) are built by `build.sh` with g++ 13.3
(C++17, -O2) from `speculate.cpp`. The build is reproducible in one
directory: SHA-256
`a9d9457cf75deaf8a1f8898201fe7fa2ad44b58f1105a12ece1a808c1232d0f1`
(`speculate.so`) and
`35947ca418967407dbf60322b403eb1c97912c746be727b3cecd871ed3ac3542`
(`speculate.debug`).

g++ devirtualizes the call of `get()` in each `run()` speculatively: it
compares the vtable slot with the one definition it knows and, when they
are equal, runs an inlined copy of it.

- `Base::run` (0x1170) inlines `Derived::get` (0x12a0), which reads
  `Derived::d` at 0x10: no member of `Base`, whose only field is `b` at
  0x8.
- `Own::run` (0x11a0) inlines `Own::get` (0x1160), which reads `Own::o` at
  0x10, a member of `Own`.
