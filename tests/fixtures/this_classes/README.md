# this_classes

`shapes.so` (x86-64 ELF) and `shapes.dll` (x86-64 PE) are built by
`build.sh` from `shapes.cpp` with zig 0.17.1 (`zig c++ -O2`, hidden
visibility, no runtime libraries, stripped). Both keep their Itanium RTTI;
the three C++ runtime vtables it points to are undefined on ELF and imported
on PE. The build is reproducible. `shapes-tables.so` is the same code with
only its `_ZTV` vtable symbols (SHA-256
`61c7c0f1fdd96980b13f46cdd75c2d943fd7de5da3c1ecd2485fb08c0f1e0a3c`): their
sizes give the tables' extent, which a stripped image does not.

| Function | ELF | PE | Its object |
|---|---|---|---|
| `groom(Dog*, int)` | 0x1b10 | 0x180001070 | only `Dog::sound` calls it, with `this` |
| `poke(Animal*, int)` | 0x1b30 | 0x180001090 | a Dog and a Cat from `entry`, a Puppy through `relay` |
| `relay(Animal*, int)` | 0x1b60 | 0x1800010c0 | hands its parameter on to `poke` |
| `entry` | 0x1b80 | 0x1800010e0 | calls `tag` on the Dog it made, after other calls |
| `Dog::sound` | 0x1c80 | 0x1800011e0 | Dog's vtable holds it |
| `Dog::tag` (second base) | 0x1cb0 | 0x180001220 | Dog's vtable for its `Named` base at 0x10 holds it |

None of `groom`, `poke` and `relay` is in a vtable or has its address taken,
so the direct calls the image holds are all their callers.
In `entry` all three objects lie in one room, and `poke` gets the first one
before the others: what its virtual calls run may reach them.

`apart.cpp` has a `poke` and a `relay` of the same kind, whose callers
`with_dog`, `with_cat` and `with_puppy` (through `relay`) have one object
each. `apart-gcc.so` (SHA-256
`e15646f39691e3f8805296bb127c98fe365876a2a091649b49df031a22c4484c`,
`poke` at 0x1000, only `_ZTV` symbols) and `apart-msvc.dll` (SHA-256
`a252d8069c64bebbf97d82c39705073d6c79616f6c9f7be06918fcc7f488ce74`,
`poke` at 0x180001010) are built by `build_apart.sh` with g++ 13.3.0 and
cl 19.50.35741.
