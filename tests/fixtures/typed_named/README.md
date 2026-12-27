# typed_named

`build.sh` builds `named-o1`, `named-o2` (`.dll` with `.pdb`) from `lib.cpp` and `use.cpp` by MSVC 14.50
(cl.exe, x64, `/O1` and `/O2`) under Wine with msvc-wine, without the C runtime. Synthetic names only; the
images are never run. SHA-256:

| File | SHA-256 |
|---|---|
| `named-o1.dll` | `7954ceff49d9f9e811dad842f33d62759505c2a7afc73f4c41dc9ffed38c138c` |
| `named-o1.pdb` | `6d0cab29142b6e19954fef717cd174e8b88dc38da578ae11fa519a8f859e9b9d` |
| `named-o2.dll` | `e88767a37a4ec480f874cd524ef5650877fee9b1fddb752ae9cd646b064d8690` |
| `named-o2.pdb` | `e84515fe2120040f18ee768fca5d19c671cdba43c93f229af2b1533b2c8eabef` |

`lib.cpp` is a library built without debug information: the PDB has only the decorated names of its functions.
Each returns what its last call, through a pointer, left in RAX, or a constant, so that its code does not say
whether it returns anything; `use.cpp` has debug information and calls them. `merged_a` and `merged_b` return
other types and are one function after linking; `large` returns a structure through a pointer the caller
passes, `weight` a number in XMM0, and `ready` hands on a call of no known type.
Read by the tests `a_decorated_name_*` of `tests/called_types.rs`.
