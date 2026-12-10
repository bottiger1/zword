# exported_callers

`exported.so` (x86-64 ELF) is built by `build.sh` from `exported.cpp`:
compiled with zig 0.17.1 (`zig c++ -O2`, hidden visibility, no runtime
libraries) and linked with GNU ld 2.46 (`-z noseparate-code`, stripped),
which puts the dynamic symbol table in the executable segment. It keeps
its Itanium RTTI; the C++ runtime vtables it points to are undefined. The
build is reproducible. SHA-256
`df3ffd13dfe8922e5f6d9f03a474179990b224382c1527e8860021ee0129496b`.

The exported `poke` (0x400) makes a virtual call through its parameter and
returns the result. Its only caller in the library, the exported `feed`
(0x410), passes a new `Dog` and ignores the result.
