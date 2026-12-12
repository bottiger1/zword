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

## anon_pqr.dll and anon_pqr.pdb

`build_pdb.sh` builds `anon_pqr.dll` (x86-64 PE) and its PDB with MSVC
cl 14.50 under Wine (`/O2 /GR`, `/OPT:REF /OPT:ICF`) from three units that
each define their own `Cell` in an anonymous namespace, with different
members and code: `anon_p.cpp` (`{ vptr; long long a; long long c; }`) and
`anon_q.cpp` (`{ vptr; int lo; int hi; long long c; }`), compiled with
`/Zi`, and `anon_r.cpp` (`{ vptr; short s; long long c; }`), compiled
without. The destructors differ, so the linker folds no two classes'
code. The PDB describes the first two, as `` `anonymous-namespace'::Cell ``
and `` `anonymous-namespace'::Cell#2 ``, and its procedure records give
the addresses of their member functions. The PE build is not reproducible
(its header has a time stamp). SHA-256
`455efbd7174f4ef9ea027c85333067afaceea70b9058562a40e6dae20c2db8f1`
(`anon_pqr.dll`) and
`bc4e83ecbdff6838f95efb6000af23f207491325f6853d752fa2b51a00b80eb9`
(`anon_pqr.pdb`).
