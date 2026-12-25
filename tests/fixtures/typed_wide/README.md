# typed_wide

`wide.cpp` built by `build.sh`: `wide.dll` with `wide.pdb` by MSVC 14.50 (cl.exe 19.50.35741, x64,
`/O2`) under Wine with msvc-wine, without the C runtime, and `wide.so` by g++ 13.3.0 (`-O2`) with its
DWARF. Synthetic names only; neither is ever run. SHA-256:

| File | SHA-256 |
|---|---|
| `wide.dll` | `2b39108eb4b0dae785c49ec2a22698326a0490ed8965607e0eb884449dbb91bb` |
| `wide.pdb` | `65d6bebcc220f37a37d32ac6cbfd7b0139b0aa77aa133da7435aecfef268a9b7` |
| `wide.so` | `75858c894ece0eb1d8d4b359c2fa6a7da11d180294073396bf724931f3274b69` |

Neighbouring members given constants with one store, a structure with a byte no member has, a
bit-field and a union cleared the same way, and a flag tested in one byte of an integer.
Read by the test `a_constant_over_several_members_is_given_to_each`.
