# typed_starts

`starts.cpp` built by `build.sh`: `starts.dll` with `starts.pdb` by MSVC 14.50 (cl.exe, x64, `/O2`)
under Wine with msvc-wine, without the C runtime, and `starts.so` by g++ 13 (`-O2`, DWARF).
Synthetic names only; neither is ever run. SHA-256:

| File | SHA-256 |
|---|---|
| `starts.dll` | `975095a23077118a51dce74412a9dbdde301bd962fb3567c829c63d609f45eaf` |
| `starts.pdb` | `db1ea3c346dd4e75696cb1f4f88f8589760522bcb5dc396210bafd79ffd8e049` |
| `starts.so` | `0198f2adb21e30bb7434aa3c44a450797ed97bebceea43641605ef990859fd69` |

Objects given to a reference parameter whose address is also that of a member, of a class derived
from them, or the result of a call that returns a reference, and other types at such an address.
Parameters that are references, members that a class hides or has from two bases, and a function
with an overload for the derived class.
Read by the test `an_object_at_the_start_of_a_place_is_given_by_name`.
