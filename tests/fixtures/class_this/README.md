# class_this

`build.sh` builds `shared.so` from `shared.cpp` with g++ 13.3 (C++17,
`-O2`, `-ffunction-sections`), linked by the ld.lld of zig 0.17.1 with
`--icf=all` and stripped but for its `_ZTV` vtable symbols. The build is
reproducible in one directory: SHA-256
`30835f23e76c39f3f58c37ceb08284bbed79b8e989cb2d632261389b22097824`.

`Left::get` and `Right::get` read the 8 bytes at 0x8 and fold into one
body, which the tables of Left and Right hold. The body is placed in their
shared base `Root`. No `Root` is built, so its vtable is never emitted.
No method of Root lays out a field of it, so the classes header only
declares `struct Class_Root;` and defines no structure for it.
