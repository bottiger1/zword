# built_objects

`build.sh` builds `built.cpp` with g++ 13.3.0 (`gcc-O0.so`, `gcc-O2.so`,
x86-64 ELF, stripped) and MSVC cl 19.50.35741 (`msvc-Od.dll`, `msvc-O2.dll`,
x86-64 PE, without the C runtime), and `typed.cpp` with the same g++
(`typed-O0.so`, `typed-O2.so`, with their symbols).

`built.cpp` has functions that write the address of a virtual table: `scan`
and `probe` build an object in their own frame, `fill` one inside what their
argument points to, `adopt` one elsewhere, `refit` one at their argument on
some paths only, and `put_*` one at their argument on every path. The
exported `after_*` call a virtual function of their own argument after one of
the first kinds (it is no `Finder`); the `on_*` call one of an object that
was built (`on_board` and `on_either` of a `Board`, the others of a
`Finder`).

`rebuilt.cpp` (`rebuilt-gcc-O1.so`, `rebuilt-gcc-O2.so`, stripped, and
`rebuilt-msvc-O1.dll`, `rebuilt-msvc-O2.dll`, by the same compilers) builds a
`Box` in the room of a `Round`: through a pointer read from memory, handed
back by a call, kept in a global or a structure, chosen on two paths, in a
loop, as an argument on the stack. The calls of the exported `box_*` are ones
of the `Box`, that of `round_touched` one of the `Round`. `saw_then_paint`
has objects of two scopes in one room. Built with `-DMAIN` it prints the
class each call runs (1 Round, 2 Box, 3 Paint, 5 Saw).

`based.cpp` (`based-gcc-O1.so`, `based-gcc-O2.so`, `based-msvc-O1.dll`,
`based-msvc-O2.dll`, built like `rebuilt.cpp`) builds the second object from a
pointer to the second base of the first one, or to a member of it with a
virtual function. The calls of `busy_*` are ones of `Busy`, that of
`other_owner` one of `Other`, those of `idle_*` ones of the first object, an
`Idle`. Built with `-DMAIN` it prints the class each call runs (1 Idle,
2 Busy, 4 Other).

`behind.cpp` (`behind-gcc-O1.so`, `behind-gcc-O2.so`, `behind-msvc-O1.dll`,
`behind-msvc-O2.dll`, built like `rebuilt.cpp`) gives a function an address in
the object, or after its end, at which no virtual table is stored: the end of
an array, a base without a virtual function, a plain member. `note` keeps the
object's address and `swap_noted`, which is given none, uses it. The calls of
`tri_*` are ones of a `Tri` built there again, that of `done_expired` one of a
`Done`, those of `round_*` ones of the first object, a `Round`. `raise`
shows that it leaves the object alone, `counted` (it calls an unknown
function) does not. The parameter of `asked`, which `passes_tri` calls, is a
`Tri`. Built with `-DMAIN` it prints the class each call runs (1 Round, 2 Tri,
4 Done, 5 Reel).

`typed.cpp` has virtual calls on parameters whose class is in the function's
symbol: after the address of a result returned in memory (`Owner::ask`),
after a floating-point parameter (`scaled`), and through a cast to a derived
class, in a slot the declared class does not have (`hollow`); in a member of
a class without a virtual function (`Kit::both`), which the symbol does not
tell from a namespace's function; and in one that never returns (`endless`).

| File | SHA-256 |
|---|---|
| `based-gcc-O1.so` | `d0f49318dc438300a43be60170a80c442837e4cba4988b7757274b45effd7248` |
| `based-gcc-O2.so` | `489f09fa9a7fb57e683e961c0b9db29b8567172fa6236f9766b1602a20ba4833` |
| `based-msvc-O1.dll` | `24542da569c30fef9454c3f9cbfa47739d216c1e82b856e1b2482fae1e76a8d7` |
| `based-msvc-O2.dll` | `b090e66e2f0ed838c63175249b254a54fe344ad45416c36a30af20ac24f984cc` |
| `behind-gcc-O1.so` | `c646c9dada2b32760c1fa737a080d0811b6e90069fe079da93377fb68850e80a` |
| `behind-gcc-O2.so` | `86636fd093023320a3fd6a8f3954f05303443f503a95a5f1fc47a19277576e0e` |
| `behind-msvc-O1.dll` | `3170875bcc62e7d77b954d5987dd89507ba28cca6d9866c25d84aadf75b896b8` |
| `behind-msvc-O2.dll` | `ac1bdaa81922247301b99c2bda705be65129fb5b6684e51fc8f25e3fa8f34016` |
| `gcc-O0.so` | `82eac6d0bfd3c315a4472f7d1e5b00cf5b078a0b42442e859a3120a154c0e32e` |
| `gcc-O2.so` | `6b1caabca9f0387aa5d88a589298907e21a33f022cbe31a62bf91ff9c3de2351` |
| `msvc-O2.dll` | `db13b46990ac852130ed328290a2aea741ba732c6baf410cb49a074b3b6fbd54` |
| `msvc-Od.dll` | `4f648d6838fe7cc84cdaf5ed86360c687b8c7a42cec1a1b80151c6684c6b3a31` |
| `rebuilt-gcc-O1.so` | `9a124df4c32a0f4a51240348dbb1bf9468bcd0c4640c340e133b837d01b258fb` |
| `rebuilt-gcc-O2.so` | `b34b410dad145cebccd79079861f13c93641c05122677b7965cce25413445bc5` |
| `rebuilt-msvc-O1.dll` | `c5e1166089ef9ec0e99d6b92893d2f3da94a183b7486293dc879f4adfd6a22c9` |
| `rebuilt-msvc-O2.dll` | `596aae520006832dd5e77939ea5d746d5b4f619c8e842dd378e21ee53e5f2487` |
| `typed-O0.so` | `c0b09938d44b663da0e180f07f1de120fd4869e8dfbaf04fcb6d69cf17ee3006` |
| `typed-O2.so` | `419e521839a053271f896ced6c91a93b22b90c1d93ae64ac095284f167583ed5` |
