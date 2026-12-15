# class_fold

`build.sh` builds three images with g++ 13.3 (C++17, `-O2`,
`-ffunction-sections`) and, where it says so, the ld.lld of zig 0.17.1
with `--icf=all`. The builds are reproducible in one directory.

- `cross.so` (SHA-256
  `c35223c73edf1c4a50148291ae4f4cf896d466622f968c82571a8dbf85e375c9`), from
  `cross.cpp`, linked with `--icf=all` and stripped but for its `_ZTV`
  vtable symbols. `Plain::get` and `Side::get` read the 8 bytes at 0x8 and
  fold into one body. Plain's table holds it at 0x0, and the table of
  `Both` for its base `Side` at 0x10 holds it there. Plain and Both share no
  base. Through Plain's table the body reads `Plain` at 0x8, and through
  Both's it reads `Both` at 0x18.
- `tagged.so` (SHA-256
  `9849f818b53f880e25d06ed2799c0c1296ddecd793edcc917a6e537ad02b2029`), from
  `tagged.cpp` and `untagged.cpp`, both with debug information, not
  stripped. The first defines `Mark` with the ABI tag `tg`
  (`{ vptr; long a; int b; }`), which its RTTI and symbols spell
  `Mark[abi:tg]`. The second defines another `Mark` without a tag
  (`{ vptr; int lo; int hi; long c; }`). The debug information names both
  `Mark`.
- `common.so` (SHA-256
  `5a74fa678d89511dcac96faea57932fb154f284829234a8c2318acc1cc354132`), from
  `common_c.cpp`, `common_d.cpp` and `common_e.cpp`, all with debug
  information, linked with `--icf=all`, not stripped. Each defines its own
  `(anonymous namespace)::Cell`. The linker folds the three trivial
  destructors into one body that every Cell's table holds, and the `get`
  of the first two into another. The third Cell (`{ vptr; short s;
  long c; }`) has a `get` of its own.
- `held.so` (SHA-256
  `3ad5c89f58e183896da60886bbbeb9f8f6f5d4fb7337ad0408ab24c24d2134a1`), from
  `held.cpp`, linked with `--icf=all` and stripped but for its `_ZTV`
  vtable symbols. `One::get` and `Two::get` fold into one body, which is
  placed in their shared base `Base` (no table of its own). One and Two
  have no other code of their own, so that body, which their tables hold,
  is all that lays them out: 8 bytes at 0x8 each.
