# this_proofs

`proofs.so` (x86-64 ELF) is built by `build.sh` from `proofs.cpp` with g++
11.4 (`-O2 -fPIC`, hidden visibility, stripped) and gold with `--icf=all`;
`proofs.dll` (x86-64 PE) with MSVC cl 14.50 (`/O2 /GR`) and `/OPT:ICF`.
Both linkers fold functions with the same code into one body. The PE
build is not reproducible (its header has a time stamp). SHA-256:
`proofs.so`
`089192dbb11158b9004ce605b0e338bc5a410b69de292ae718295f31e1f558c6`,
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

On PE, `peekers` directly follows Box's vtable for `Named`, so its word
reads as one more slot of that table.
