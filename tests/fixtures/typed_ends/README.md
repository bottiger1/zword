# typed_ends

`ends.cpp` built by `build.sh`: `ends.dll` with `ends.pdb` by MSVC 14.50 (cl.exe 19.50.35741, x64,
`/O2`) under Wine with msvc-wine, without the C runtime, and `ends.so` by g++ 13.3.0 (`-O2`) with its
DWARF. Synthetic names only; neither is ever run. SHA-256:

| File | SHA-256 |
|---|---|
| `ends.dll` | `96cca550e60528e226cbbd63e75260395272e1027f20e86c6e93e7cdd748e4a9` |
| `ends.pdb` | `1f814a39f1f9f5820e97e9570073c8826717843674e13785540915f61c5a2acc` |
| `ends.so` | `0fbe6ecc347cbdaaf5414fe61fa431dade91b291aa35c8db08ee41ba13df4212` |

`compared` and `loaded` follow a pointer that a condition compares with null behind `&&`, or loads:
read by `a_pointer_a_condition_asks_for_keeps_its_class`. In `far_off`, `far_each` and `marked`
several branches go on to one end, some with a constant it tests: read by
`what_branches_with_constants_go_on_to_prints_once`. Both in `tests/types.rs`.
