# shared_tails

Tails a function reaches from more than one place. `tails.c` builds with
`build.sh` (gcc 13.3, zig cc 0.17.1, cl 19.50), and `join.c` with gcc
15.2 alone; each output is reproducible.

| file | sha256 |
|---|---|
| tails_gcc.so | bb749daf3f0b4122981036adbeaefaa43d09a7d63031f70bc8a651d8a9c73cde |
| tails_clang.so | f3519ea5c0c2dde1ae300ae735bd26053097724008f23037c39255938f7f5918 |
| tails_cl.dll | 3f185dd72db8629117935f06e553c213689494a028f560379a010865de88a4b7 |
| join_gcc.so | 1ecc0d5f1a5bf674c29c01312a8edd3e5fc071cd09fa55fced71f86fb5d6b3f3 |

Addresses (gcc / clang / cl):

| function | gcc | clang | cl |
|---|---|---|---|
| tl_invert | 0x1150 | 0x17d0 | 0x1800010e0 |
| tl_arm | 0x11f0 | 0x1850 | 0x180001060 |
| tl_leaves | 0x1270 | 0x18c0 | 0x180001160 |
| tl_repeated | 0x1310 | 0x1940 | 0x1800011f0 |

gcc writes the tail of `tl_invert` and `tl_arm` twice in the code
itself (`if (busy) { T } R; T`, `if (busy) { R; T } T`): those copies
are the compiler's and stay. clang and cl lay out both with the tail
once, printed once. In `tl_leaves` the rest returns on a path of its own,
and in `tl_repeated` the compiler repeats the tail itself: both keep two
copies.

`jn_dot` (join_gcc.so, 0x1000) reaches its `out:` tail from inside one
arm of an `if`/`else` and from after it. The layout prints that tail
again in each place a `goto` to it would stand; the text prints it once,
after the `if`/`else`, with the inner test joined to the one after it
(`if (p[1] != 'x' && c == '.')`).

`kp_loopgoto` (`keep.c`, `keep_gcc.so`, 0x1040; gcc 13.3 at `-O1`,
sha256 bc655057c2244c5f7083a3595ca704a8c1c88c91c582183b591f867184e5aab9)
reaches its `done:` tail from inside two loops. Kept once, behind a
label, it costs a `goto` and prints no fewer lines than the copies, so
the copies stay: 44 lines, no `goto`.
