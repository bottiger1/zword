# vtable_groups

`groups.so` and `shaped.so` (x86-64 ELF: g++ 11.4, `-O2 -fPIC`, hidden
visibility, `-ffunction-sections -fdata-sections`, gold with `--icf=all`,
stripped) are built by `build.sh` from `groups.cpp` and `shaped.cpp`. The
build is reproducible. SHA-256: `groups.so`
`7493cc1a6fd346103e9acb34e948f01952a87035f4084d261b3b8fe727e94d79`,
`shaped.so`
`998d99013d1df6b4e9f6455fdfeda8f67dd210e75f78ff93a0fcf9846c7a4458`.

An Itanium class's vtables form one object: its primary table, then a
table for each further base, each after an offset-to-top word and the
class's typeinfo pointer. Words that run straight into such a header are
all slots of the table before it.

| Function | Address | Its table |
|---|---|---|
| `M::b` | 0xc00 | M's primary table, which M's table for B at 0x10 follows |
| `M::m` | 0xc10 | the same |
| `M::b` for B (thunk) | 0xc60 | M's table for B, the last of the group; the static `after_m` (`twin`, `twin2`) follows it |
| `N::a` | 0xb80 | N's primary table; N has a virtual base |
| `N::n` | 0xbc0 | the same |
| `X::p` | 0x9f0 | X's table (`shaped.so`) |
| `X::q` | 0xa10 | the same; the static `shaped` follows it, an offset-to-top word and Y's typeinfo pointer as a table of Y would start |
