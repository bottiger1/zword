# class_anon

`anon.debug` (x86-64 ELF) and `anon.so` (the same build, stripped but for
its `_ZTV` vtable symbols) are built by `build.sh` with g++ 13.3 (C++17)
from `anon_a.cpp`, compiled with debug information, and `anon_b.cpp`,
compiled without. The build is reproducible in one directory: SHA-256
`55c591a60efd049e4109f873e227e3584d95c06ec87fbb52e2b1f01a9e4a968d`
(`anon.so`) and
`e1c2e7603914e6b24a1630bbac7275c539f542211924902a4ee2eba63fb52eab`
(`anon.debug`).

Each unit defines its own `(anonymous namespace)::An`, with its own
vtable and RTTI: `{ vptr; long a; long c; }` in `anon_a.cpp` and
`{ vptr; int lo; int hi; long c; }` in `anon_b.cpp`. Their names, and the
mangled names of their members, are the same. The debug information
describes only the first.
