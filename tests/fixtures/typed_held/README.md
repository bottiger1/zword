# typed_held

`held.cpp` built by `build.sh`: `held.dll` with `held.pdb` by MSVC 14.50 (cl.exe 19.50.35741, x64,
`/O2`) under Wine with msvc-wine, without the C runtime, and `held.so` by g++ 13.3.0 (`-O2`) with its
DWARF. Synthetic names only; neither is ever run. SHA-256:

| File | SHA-256 |
|---|---|
| `held.dll` | `54fa590ed94a88203c3596c54fdf6e784159b100dc45d117851343efb521f17a` |
| `held.pdb` | `07248be592632f176a46c351ed1637a24dcf7557581d8416ed6e688a9cd11c4e` |
| `held.so` | `5efda920c12fe6459723d4f4b12c3b68dde6435127efd1cb1711c6f440f36429` |

Constants given to members that are `const` or `volatile`, by themselves, by a typedef, as an array or
as a part of what is, behind pointers, in the frame and in globals. `k18` and `k21` have none of it.
Read by the test `a_constant_keeps_its_bytes_in_const_volatile_and_union_members`.
