# typed_kept

`kept.cpp` built by `build.sh`: `kept.dll` with `kept.pdb` by MSVC 14.50 (cl.exe, x64, `/O2`)
under Wine with msvc-wine, without the C runtime, and `kept.so` by g++ 13 (`-O2`, DWARF).
Synthetic names only; neither is ever run. SHA-256:

| File | SHA-256 |
|---|---|
| `kept.dll` | `bb57a9fdc155b863a64f2132b58f3e958b029892ed8ded176d976d61856dc06c` |
| `kept.pdb` | `533f535840dbc7bf0c1c76258deade71e8a0c171f7ef3cbe65ac1157597928d2` |
| `kept.so` | `e1cb70395997efc1928a668574f80c8f3e4c9f6de9b5a5d1f3eef84699c5d056` |

Memory that a function returning `void *` gives, stored to a member that says what it is of, and
values where the member does not say it: `void *`, a union, a number, a store on one path, memory
written before it is `const`, memory of a derived class, two members that disagree and a result of
another type. Read by the test `memory_a_call_returns_is_what_the_member_it_is_kept_in_says`.
