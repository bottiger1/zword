# vtable_groups

`groups.so`, `shaped.so`, `fakehdr.so`, `fakehdr-icf.so`, `lasthdr.so`,
`podbase.so`, `fakebase.so`, `fakebase-chain.so`, `fakebase-tilist.so`,
`fakebase-fold.so` and `fakebase-tilist-symbols.so` (`fakebase-tilist.so`
before stripping) (x86-64 ELF: g++ 13.3, `-O2 -fPIC`, hidden visibility,
`-ffunction-sections -fdata-sections`, stripped; gold with `--icf=all`,
but the default linker for `fakehdr.so` and the `fakebase` builds other
than `fakebase-fold.so`) are built by `build.sh` from `groups.cpp`,
`shaped.cpp`, `fakehdr.cpp`, `lasthdr.cpp`, `podbase.cpp` and
`fakebase.cpp` (`-DCHAIN`, `-DTILIST`, `-DFOLD`). The build is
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
`f766978ce32645592435fabd26aed3b48c4ece51ab4b3e6d582965969d750c57`,
`fakebase.so`
`c0e06765de11c305b05a1d03375f70c55a54d92670a53b1f4147111391e5319f`,
`fakebase-chain.so`
`f6d7b7c4cba6ae5be2ae3a2ace7fd476deaf00ee287a95afd898c67f54082f87`,
`fakebase-tilist.so`
`17c83e9cbb0a24eb0aa276504745ebd9b3e43577413bafedcb93e25cbd896915`,
`fakebase-fold.so`
`1b6c0d3a0a6a44bd500db9e5c7164d53a65f8ccd2eb8cbdd40772c924de4b281`,
`fakebase-tilist-symbols.so`
`70c1e7683ef82bc2b236a3aee18a2f0b791823342d0291bd9fcccaef3910df29`.

An Itanium class's vtables form one object: its primary table, then a
table for each further base, each after an offset-to-top word and the
class's typeinfo pointer. Ordinary data can be shaped like such a header
right after any table, and like the primary table of a class that has
none (a `type_info` pointer after a zero word), so words that run into a
header of the same class are no evidence of the table's extent: in each
image below, every function the tables hold is evidence only.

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
| `R::r` | 0x1120 | R's only table (`fakebase.so`); P, at 0x10, has none; `fakeP`, a zero word, P's typeinfo pointer and `pfun`, is shaped like a table of P; the static `shaped` follows R's table: `twin`, then an offset-to-top word for 0x10 and R's typeinfo pointer |
| `twin` | 0x1140 | `shaped`'s first word |
| `R::r`, `twin` | 0x1120, 0x1140 | `fakebase-chain.so`: P's base PB, plain data too, is the one `fakeP` names |
| `R::r`, `twin` | 0x1120, 0x1140 | `fakebase-tilist.so`: an ordinary list of `type_info` pointers that code reads names P after a null word |
| `R::r` and `twin` | 0x900 | `fakebase-fold.so`: gold folds the two |

With its symbols (`fakebase-tilist-symbols.so`), the tables inside the
`_ZTV` symbols of A and R prove the vtable pointers of A and R at 0; the
header shapes do not: P's "table" (from `tlist`) and R's for 0x10 (from
`shaped`) prove no vtable pointer.
