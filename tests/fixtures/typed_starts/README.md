# typed_starts

`starts.cpp` built by `build.sh`: `starts.dll` with `starts.pdb` by MSVC 14.50 (cl.exe, x64, `/O2`)
under Wine with msvc-wine, without the C runtime, and `starts.so` by g++ 13 (`-O2`, DWARF).
Synthetic names only; neither is ever run. SHA-256:

| File | SHA-256 |
|---|---|
| `starts.dll` | `b6c6436b2c04f502d8a0ecc00c6757d076eeccba576401c91d9f150c634ea2b5` |
| `starts.pdb` | `555714ae11ca589721c4b5f99a60626300198128974d9060ad1d9c30f365a49e` |
| `starts.so` | `e7b3da612b766dabb373a82aa8902d998f75fdd916e5a08fbd5d5dc6db726df4` |

Objects given to a reference parameter whose address is also that of a member, of a class derived
from them, or the result of a call that returns a reference, and other types at such an address.
Read by the test `an_object_at_the_start_of_a_place_is_given_by_name`.
