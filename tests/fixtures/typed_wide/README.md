# typed_wide

`wide.cpp` built by `build.sh`: `wide.dll` with `wide.pdb` by MSVC 14.50 (cl.exe 19.50.35741, x64,
`/O2`) under Wine with msvc-wine, without the C runtime, and `wide.so` by g++ 13.3.0 (`-O2`) with its
DWARF. Synthetic names only; neither is ever run. SHA-256:

| File | SHA-256 |
|---|---|
| `wide.dll` | `09a1a784c8bf708907a9034ce3b371e67966ab3e32374d3c55a9d2a505c3c57d` |
| `wide.pdb` | `6acc667b4257bcbaf9cd16f8a207ea63aaef15ef667cc508e13393818278256e` |
| `wide.so` | `5e4a76521207483b5ffa4cee1909a4e778ec7e1ea23d066d32c780adcebaa1ad` |

Neighbouring members given constants with one store, a structure with a byte no member has, a
bit-field and a union cleared the same way, and a flag tested in one byte of an integer.
`struct timer`: `float`s and enumerations given constants, one with the name of a parameter, one
with none, and a `const` member.
Read by the test `a_constant_over_several_members_is_given_to_each`.
