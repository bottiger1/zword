# typed_unnamed

`unnamed.cpp` built by `build.sh`: `unnamed.dll` (`/O2`) and `unnamed-od.dll` (`/Od`) with their PDBs by
MSVC 14.50 (cl.exe 19.50.35741, x64) under Wine with msvc-wine, without the C runtime.
Synthetic names only; neither is ever run. SHA-256:

| File | SHA-256 |
|---|---|
| `unnamed.dll` | `291671b4fcd7b8c3bba8ea8eea3e4c83e1230d4e17e954df091c4377e9fac403` |
| `unnamed.pdb` | `d123c1a8c4af5b7af659a0fc1915fbbed8720805cf5d369337e974e343a96186` |
| `unnamed-od.dll` | `8f77ce76a3019ce16bd6030c9b695cf316d0bbe2989214375199cf2f6bb05654` |
| `unnamed-od.pdb` | `ac709e8123e4bc129eb458edae789a32d5205523c40cfc49f67cbca271e09612` |

Functions with parameters that have no name, which the PDB calls `__formal` each, before, between and
after ones that have one. Read by the test `parameters_without_a_name_leave_the_others_in_place`.
