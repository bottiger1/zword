# typed_consts

`consts.cpp` built by `build.sh`: `consts.dll` (`/O2`) and `consts-od.dll` (`/Od`) with their PDBs by
MSVC 14.50 (cl.exe 19.50.35741, x64) under Wine with msvc-wine, without the C runtime.
Synthetic names only; neither is ever run. SHA-256:

| File | SHA-256 |
|---|---|
| `consts.dll` | `223970f02a09fb87554cabe5e87c3fbacdd9b578fba19729d85f1a9b38bb2aa6` |
| `consts.pdb` | `f8c07f841777ba61d896a702a5db27bd1cfbaf0470b6c1ca0ee4502c97ead748` |
| `consts-od.dll` | `6c091bf679789408311aa544bc0fdce7c1e72041964da9399156c8ce1b61e679` |
| `consts-od.pdb` | `bd4ed0462ba72bcb6145e993c21626852432880b7dd3bc59855cee7cd380cede` |

Functions whose parameters are `const` or `volatile` in the definition and not in the declaration
before it, or the other way round, and one that takes a class of four bytes by the address of a copy.
Read by the test `a_parameter_const_in_one_place_only_is_named_and_typed`.
