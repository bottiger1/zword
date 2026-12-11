# virtual_static

`virt.so` (x86-64 ELF) and `virt.dll` (x86-64 PE) are built by `build.sh`
from `virt.cpp` with zig 0.17.1 (`zig c++ -O2`, no runtime libraries,
stripped), with their RTTI. `virt-tables.so` is the same code with only
its `_ZTV` vtable symbols (SHA-256
`91a3ffe35346632ad6158a6dbc981303427d3e82f17d1c30dcbbf80f4e778260`).

`Crate::total` calls `volume` through its own object's vtable (slot 2). Its
`this` is a `Crate` only because `Crate`'s vtable holds the function: a
static type. No class in the image overrides `volume`, but the call is
still an indirect call through the object's vtable.

| Function | ELF | PE |
|---|---|---|
| `Crate::volume` | 0x16d0 | |
| `Crate::total` | 0x16f0 | 0x180001120 |
| its call of slot 2 | 0x16fb | 0x180001130 |
