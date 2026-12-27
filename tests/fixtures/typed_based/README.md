# typed_based

`build.sh` builds `based.cpp`: `based-o1`, `based-o2` (`.dll` with `.pdb`) by MSVC 14.50 (cl.exe, x64, `/O1`
and `/O2`) under Wine with msvc-wine, and `based-o1.so`, `based-o2.so`, `based-os.so` by g++ 13 (`-O1`, `-O2`,
`-Os`, DWARF), without the C runtime. Synthetic names only; the images are never run. SHA-256:

| File | SHA-256 |
|---|---|
| `based-o1.dll` | `47e457d9e360ced07c8a83095e44cf338b002b98d869c161d7037c30a3a2e48f` |
| `based-o1.pdb` | `789d97dc2ac1f33c93a59198c5af1e94127339108c11e604ecdd9b8b70a307ef` |
| `based-o1.so` | `259b90542a01a5cab12f7dd0d7e449a9aff22142f5304f24461b73db65e9d373` |
| `based-o2.dll` | `6e17e8deb8e99ba22ed88fe938e780b6b7935553191d0ec295a681ac033ed06f` |
| `based-o2.pdb` | `6e3f9ebf38265a5b3cd70a3abdc84a5e58f98804214996bebf6d9d5b19816156` |
| `based-o2.so` | `c549aea2d4a487e6547c554a208b66300c2808c2862ad60b9b823e130ff9b299` |
| `based-os.so` | `9bd9c48c6a9df02b34a2abbc07fca5a1081693584a31f825baf45902c33c2cf2` |

Memory a function returns as `void *`, kept in a member of a class with an empty base, which is at the place
of the first member, or of a class whose name has the type of a function in it; and members that do not say
what the memory is: one of a union, `void *`, two that disagree, a store on one path, and memory written as
numbers of another width. Read by the tests of `tests/called_types.rs`.
