# class_speculate

`speculate.debug` (x86-64 ELF) and `speculate.so` (the same build, stripped
but for its `_ZTV` vtable symbols) are built by `build.sh` with g++ 13.3
(C++17, -O2) from `speculate.cpp`. The build is reproducible in one
directory: SHA-256
`a9d9457cf75deaf8a1f8898201fe7fa2ad44b58f1105a12ece1a808c1232d0f1`
(`speculate.so`) and
`35947ca418967407dbf60322b403eb1c97912c746be727b3cecd871ed3ac3542`
(`speculate.debug`).

g++ devirtualizes the call of `get()` in each `run()` speculatively: it
compares the vtable slot with the one definition it knows and, when they
are equal, runs an inlined copy of it.

- `Base::run` (0x1170) inlines `Derived::get` (0x12a0), which reads
  `Derived::d` at 0x10: no member of `Base`, whose only field is `b` at
  0x8.
- `Own::run` (0x11a0) inlines `Own::get` (0x1160), which reads `Own::o` at
  0x10, a member of `Own`.

## guard_got.so and guard_clang.so

`build.sh` also builds `guard.cpp` twice, each stripped but for its `_ZTV`
vtable symbols: with g++ 13.3 and default visibility into `guard_got.so`
(SHA-256 `534a01ecb2be857d32b2e6c460e867d2bc2fbea7888f224d155a5d133a1ae9f3`),
and with clang 18 and hidden visibility into `guard_clang.so` (SHA-256
`d4771aef3d674b544d4cd273f838d01bcacc53a0b872ad1b13b46fbebd5bb16f`).

- `Base::run` and `Own::run` are as in `speculate.cpp`. In `guard_got.so`
  g++ reads the address of `Derived::get` from the GOT, so the text
  compares the slot with a global (`g_…`); the address of `Own::get` is a
  local alias (`sub_…`).
- `Outer::run` tests two slots of its table for two overrides of `Inner`,
  one test inside the other, and reads `Inner::y` (0x10 under the first,
  0x18 under both): no members of `Outer`, whose only field is `x` at 0x8.
  clang reads the table as a typed pointer and its slots as fields
  (`v1->field_10`), and returns early from the first test (`!=`).

## hook.so

`build.sh` also builds `hook.cpp` with g++ 13.3 and default visibility
into `hook.so`, stripped but for its `_ZTV` vtable symbols (SHA-256
`678279be63e0b4da31210ef44f1baddd3f25190eebdc753261dfaa5e41ad34c6`).
`Hooked::run` compares the slot of `get` with a hidden writable pointer
(`hook`, in `.data`), which a relocation binds to `Hooker::get` but the
program may change: no GOT slot, so no test of the object's class. Under
it, `Hooked::run` reads 0x20 (`Hooked::w[2]`), a member of `Hooked`.
