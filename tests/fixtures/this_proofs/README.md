# this_proofs

`proofs.so` (x86-64 ELF) is built by `build.sh` from `proofs.cpp` with g++
11.4 (`-O2 -fPIC`, hidden visibility, stripped) and gold with `--icf=all`,
`proofs-symbols.so` the same way with its symbol table (functions at the
same addresses), `proofs-tables.so` from it with only the four `_ZTV`
vtable symbols kept (`objcopy`);
`proofs.dll` (x86-64 PE) with MSVC cl 14.50 (`/O2 /GR`) and `/OPT:ICF`.
Both linkers fold functions with the same code into one body. The PE
build is not reproducible (its header has a time stamp). SHA-256:
`proofs.so`
`089192dbb11158b9004ce605b0e338bc5a410b69de292ae718295f31e1f558c6`,
`proofs-symbols.so`
`c35c27feced0ed7fa4644e42bc644be72814db4fe315aee601a3497a20a3a13e`,
`proofs-tables.so`
`08a0d7886aab4abe2b58b79c595055acda98b86235b52d3b5c210c8ec441c7c2`,
`proofs.dll`
`5446c339e2a985764d5fc6ce200fdacb8e134d4b285cfac99c9f75d19c4b9a6e`.

| Function | ELF | PE | Who enters it |
|---|---|---|---|
| `Shape::sides` | 0xb10 | 0x180001010 | only the vtables of Shape, Square and Box |
| `Box::code` | 0xb20 | | only Box's vtable |
| `Named::code` | 0xb30 | | only Named's vtable |
| `Shape::area` | 0xb40 | 0x180001000 | the vtables, and a direct call from `Square::area` |
| `Square::area` | 0xb50 | 0x180001040 | only Square's vtable |
| `Shape::width` | 0xb60 | 0x180001020 | the vtables, and `use_counter`'s call of `Counter::get` (folded) |
| `Shape::height` | 0xb70 | 0x180001030 | the vtables, and the exported `peekers` array holding `peek` (folded) |
| `Box::code` for `Named` | 0xb80 | 0x180001060 | only Box's vtable for its `Named` base at 0x10 |

In `proofs-symbols.so`, 0xb60 has two names, `Shape::width() const` and
`Counter::get() const`.

Shape's vtable on ELF is the last object of its section, followed by
`.fini_array` and `.init_array`, whose entries (0xac0 and 0xb00, the
runtime's) are code addresses too. On PE, the exported `peekers` directly
follows Box's vtable for `Named`. Neither is a slot.

`table_after.dll` and `table_after.exe` (`/FIXED`, no relocations) are
built from `table_after.cpp` with the same MSVC options. `U::u` and the
static `uw` fold into one body (0x180001000, 0x140001000), and the linker
puts the exported `utable`, which holds `uw`, right after U's vtable.

`table_mid.so` (g++ 11.4, `-O2 -fPIC -ffunction-sections -fdata-sections`,
hidden visibility, stripped, gold with `--icf=all`; SHA-256
`7cc90ebe4406b30ee5a9f30534f49bc4958d4e6ada702959db48072f8666961a`) and
`table_mid.dll` (MSVC as above, `/Gy /OPT:REF /OPT:ICF`) are built from
`table_mid.cpp`. `U::u` and the static `uw` fold into one body (0x7b0,
0x180001000), and the static `utable`, holding `uw` and `uw2`, follows U's
vtable. Nothing refers to `utable` itself, only to its second word
(`umid`), so nothing marks where U's vtable ends.

`proofs-vtables.nm` lists the four `_ZTV` symbols of `proofs-symbols.so`
with their sizes (`nm -S`), for importing into `proofs.so`.
