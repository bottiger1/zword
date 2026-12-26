# typed_stepped

`stepped.cpp` built by `build.sh`: `stepped.dll` with `stepped.pdb` by MSVC 14.50 (cl.exe, x64, `/O2`)
under Wine with msvc-wine, without the C runtime, and `stepped.so` by g++ 13 (`-O2`, DWARF).
Synthetic names only; neither is ever run. SHA-256:

| File | SHA-256 |
|---|---|
| `stepped.dll` | `289ef5f31f1bb2747cdd99f31205f85efd2965b838561d40c3a4bc95d1ff3c74` |
| `stepped.pdb` | `cd7b4816649b39448b4d8b76b0aa56f008c9340b24025e463b6c3bb0207e5f65` |
| `stepped.so` | `7d87a8b6b45b0fe1be322c26ef7b2df2ab1f790a7c760ad5265f741ab338f5da` |

Pointers stored in members of objects on the stack: to a derived class whose address C++ would step
to the base (`a1` on, `p0` on), to members that are `const`, of unions, references and pointers to
members, and integers of every width.
Read by the test `a_pointer_is_stored_in_a_member_of_its_own_type`.
