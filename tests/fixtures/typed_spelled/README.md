# typed_spelled

`spelled.cpp` built by `build.sh`: `spelled.dll` with `spelled.pdb` by MSVC 14.50 (cl.exe 19.50.35741,
x64, `/O1 /utf-8 /GR-`) under Wine with msvc-wine, without the C runtime, and `spelled.so` by g++
13.3.0 (`-O2`) with its DWARF. Synthetic names only; neither is ever run. SHA-256:

| File | SHA-256 |
|---|---|
| `spelled.dll` | `49fe28f47cd3128c8fd03505a2d2aeaa8296d94639173cc73b0ee662422d4cd5` |
| `spelled.pdb` | `fbae130cf1eb7de743d020ae0f9fbf87e0d87898784ff7b4097f4a7e8d11aba3` |
| `spelled.so` | `a775a7630a45c2b616a77d11dc2fa4ad54baf9273e09d898c7ffecf22f022a7d` |

Members, enumerators, types, virtual functions, parameters and globals with a letter outside ASCII,
each beside one whose name spells the letter's number out (`é` and `_u00e9`). Read by the test
`a_letter_outside_ascii_never_makes_the_name_of_another`.
