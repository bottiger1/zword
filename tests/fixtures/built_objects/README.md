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

`typed.cpp` has virtual calls on parameters whose class is in the function's
symbol: after the address of a result returned in memory (`Owner::ask`),
after a floating-point parameter (`scaled`), and through a cast to a derived
class, in a slot the declared class does not have (`hollow`).

| File | SHA-256 |
|---|---|
| `gcc-O0.so` | `82eac6d0bfd3c315a4472f7d1e5b00cf5b078a0b42442e859a3120a154c0e32e` |
| `gcc-O2.so` | `6b1caabca9f0387aa5d88a589298907e21a33f022cbe31a62bf91ff9c3de2351` |
| `msvc-O2.dll` | `db13b46990ac852130ed328290a2aea741ba732c6baf410cb49a074b3b6fbd54` |
| `msvc-Od.dll` | `4f648d6838fe7cc84cdaf5ed86360c687b8c7a42cec1a1b80151c6684c6b3a31` |
| `typed-O0.so` | `591f9ad0f4688e3246020c042f88ef52466dfd644fd8080af21e9642f8a22daa` |
| `typed-O2.so` | `96a4de54b97087e537792ac127f61b7f85a9be10a5dd4d93457ef230225c1d9c` |
