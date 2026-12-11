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

`fold.debug` and `fold.so` come from the second part of `build.sh`:
`anon_x.cpp`, compiled with debug information, and `anon_y.cpp`, compiled
without, each with its own `(anonymous namespace)::An`
(`{ vptr; long a; long c; }` and `{ vptr; int lo; int hi; long c; }`),
linked by ld.lld with `--icf=all`. The out-of-line `An::h` of the first and
the virtual `An::g` of the second have the same code and share one address,
as do the two classes' destructors. SHA-256
`9810c389570cc95fef4ea81e9612123451d50076a3bf6c6cab8e924e0640e830`
(`fold.so`) and
`d2af95878cee69797582048e262bfa134d2df05be676e52b3cd6245326cba60e`
(`fold.debug`).
