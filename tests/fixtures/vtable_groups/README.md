# vtable_groups

`groups.so`, `shaped.so`, `fakehdr.so`, `fakehdr-icf.so`, `lasthdr.so` and `podbase.so`
(x86-64 ELF: g++ 13.3, `-O2 -fPIC`, hidden visibility,
`-ffunction-sections -fdata-sections`, stripped; gold with `--icf=all`,
but the default linker for `fakehdr.so`) are built by `build.sh` from
`groups.cpp`, `shaped.cpp`, `fakehdr.cpp`, `lasthdr.cpp` and `podbase.cpp`. The build is
reproducible. SHA-256: `groups.so`
`7493cc1a6fd346103e9acb34e948f01952a87035f4084d261b3b8fe727e94d79`,
`shaped.so`
`998d99013d1df6b4e9f6455fdfeda8f67dd210e75f78ff93a0fcf9846c7a4458`,
`fakehdr.so`
`c6ba2d0f1a32c1d3a77654ea31021602dfbc0bc72291dfcf33a3af3206c53259`,
`fakehdr-icf.so`
`067cdc2e8dacec708600471f23fd5b33700bb2ad1cfe92358ea7ad2076e27c0a`,
`lasthdr.so`
`0dff8e9364abbd74e76ade76aa6ac8bc94713b34621254951ee1213bf138e656`,
`podbase.so`
`f766978ce32645592435fabd26aed3b48c4ece51ab4b3e6d582965969d750c57`.

An Itanium class's vtables form one object: its primary table, then a
table for each further base, each after an offset-to-top word and the
class's typeinfo pointer. Words that run straight into the header of the
table the class's RTTI places next are all slots of the table before it;
the class's bases say which tables its group has, so a header after the
last one, or one of a class with a single table, is other data. A base
whose own table is not in the image, and none of whose bases has one,
may have no table in the group (`P` in `podbase.cpp` has none, `I` has
one); a table is followed by the next of its group while a base after it
is known to have a table.

| Function | Address | Its table |
|---|---|---|
| `M::b` | 0xc00 | M's primary table, which M's table for B at 0x10 follows |
| `M::m` | 0xc10 | the same |
| `M::b` for B (thunk) | 0xc60 | M's table for B, the last of the group; the static `after_m` (`twin`, `twin2`) follows it |
| `N::a` | 0xb80 | N's primary table; N has a virtual base |
| `N::n` | 0xbc0 | the same |
| `X::p` | 0x9f0 | X's table (`shaped.so`) |
| `X::q` | 0xa10 | the same; the static `shaped` follows it, an offset-to-top word and Y's typeinfo pointer as a table of Y would start |
| `X::p` | 0x1100 | X's only table (`fakehdr.so`); the static `shaped` follows it: `uw`, then an offset-to-top word and X's own typeinfo pointer |
| `X::q` | 0x1120 | the same |
| `uw` | 0x1130 | `shaped`'s first word, entered through a pointer to the word after it; it takes a `W *` |
| `X::q` and `uw` | 0x7b0 | `fakehdr-icf.so`: gold folds the two |
| `X::p` | 0x790 | `fakehdr-icf.so`: X's only table |
| `M::b` | 0x960 | M's primary table, which M's table for B at 0x10 follows (`lasthdr.so`) |
| `M::m` | 0x970 | the same |
| `twin` | 0x990 | the static `shaped` after M's last table: `twin`, then an offset-to-top word for 0x20 and M's typeinfo pointer |
| `M::b` for B (thunk) | 0x9a0 | M's table for B, the last of the group |
| `Q::b` | 0xc40 | Q's primary table (`podbase.so`), which Q's table for B at 0x20 follows; P, at 0x10, has no table |
| `Q::n` | 0xc50 | the same |
| `T::i` | 0xc90 | T's primary table, which T's table for I at 0x10 follows; no table of I's own is in the image |
| `T::i` for I (thunk) | 0xd10 | T's table for I, which T's table for B at 0x18 follows |
| `R::r` | 0xce0 | R's only table; R's base P at 0x10 has none; the static `shaped` follows it: `twin`, then an offset-to-top word for 0x10 and R's typeinfo pointer |
| `twin` | 0xd00 | `shaped`'s first word |
