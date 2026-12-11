# class_layouts

`layouts.so` (x86-64 ELF) is built by `build.sh` from `layouts.cpp` with
g++ 13.3 (`-O2`, hidden visibility, gold with `--icf=all`), stripped but for
its `_ZTV` vtable symbols, whose sizes give the tables' extent. SHA-256
`718240fe0b1b01fdacf93a1b3f6658a6f0105493eb10ac28b97b9aebab2db24a`.

| Function | Address | Accesses through `this` |
|---|---|---|
| `Timer::left` | 0xbb0 | float at 0xc |
| `Timer::reset` | 0xbc0 | 8 bytes at 0x8 (both floats, one store) |
| `Tally::more` | 0xbd0 | 4 bytes at 0x10 |
| `Tally::add` | 0xbe0 | 8 bytes at 0x8 |
| `Pair::first` | 0xbf0 | 4 bytes at 0x8 |
| `Pair::second` | 0xc00 | 4 bytes at 0xc |
| `Pair::take` | 0xc10 | 8 bytes at 0x8 (both ints, one move) |
| `Base::sum`, `Base::twice` (folded) | 0xc20 | none |
| `Base::get` | 0xc30 | 4 bytes at 0xc |
| `Left::sum`, `Right::sum` (folded) | 0xc40 | 4 bytes at 0x10 and at 0x14 |
| `Left::twice`, `Right::twice` (folded) | 0xc50 | 4 bytes at 0x8 |

Timer's bytes 0x8 to 0x10 are reached by an 8-byte access and a 4-byte one
at 0xc: no one field. Tally has an 8-byte field and a 4-byte one. Pair's
8-byte move covers its two 4-byte fields, which are read alone too. The
bodies at 0xc40 and 0xc50 are held by the tables of Left and Right only:
the class model places them in their shared base, Base, but they run on
Left and Right objects, so `a` (0x8), `x` and `y` are fields of Left and
Right; Base's own methods read only `b` (0xc).
