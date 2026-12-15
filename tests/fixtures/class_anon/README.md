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

## anon_fold.dll and anon_fold.pdb

`build_fold.sh` builds `anon_fold.dll` (x86-64 PE) and its PDB the same
way, with every unit compiled with `/Zi`, from four units that each define
their own anonymous-namespace class:
- `anon_s.cpp` and `anon_t.cpp` each define a `Cell` with different
  members, whose non-virtual `take` returns the word at 0x10 in both. The
  linker folds the two `take` bodies into one, which no table holds.
- `anon_u.cpp` and `anon_v.cpp` each define a `Node`. The non-virtual
  `peek` of the first and the virtual `pick` of the second both return the
  word at 0x18, and the linker folds them: the body is in one `Node`'s
  table but not in the other's.

In both pairs, the PDB gives the folded address for both types of the
name, so neither type can tie to either class. The PE build is not
reproducible. SHA-256
`795fc4c44cd8f1fd7d14baedd666c77c49fe7605be8b5ffbbbd33b421fce61f8`
(`anon_fold.dll`) and
`a488e13456cbf7764272d726a3db874b51ddbb972890c026176009c5366d8edd`
(`anon_fold.pdb`).

## two_gcc.so and two_clang.so

The last part of `build.sh` compiles `anon_c.cpp` and `anon_d.cpp`, both
with debug information, each with its own `(anonymous namespace)::Cell`
(`{ vptr; long a; long c; }` and `{ vptr; int lo; int hi; long c; }`). Both
units also define an out-of-line non-virtual `Cell::take`. It links them
without folding and without stripping: with g++ 13.3 into `two_gcc.so`,
and with clang++ 18 in the other link order into `two_clang.so`. Every
member function has its own code, but the local symbols name the two
classes' members alike. The builds are reproducible in one directory:
SHA-256
`e15818748f3927181b2746f16c460c1653c47546c72322483e14f01a3759d72c`
(`two_gcc.so`) and
`b91ae8d2993999387764a6d530bdfcc1bb426654bb7b2436ee0b49e9272c588b`
(`two_clang.so`).
