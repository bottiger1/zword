# typed_public

`build.sh` builds `public.dll` with `public.pdb` from `lib.cpp` and `use.cpp`, `bases.dll` with `bases.pdb`
from `bases.cpp` and `bases_use.cpp`, by MSVC 14.50 (cl.exe, x64, `/O2`) under
Wine with msvc-wine, without the C runtime. Synthetic names only; the image is never run. SHA-256:

| File | SHA-256 |
|---|---|
| `public.dll` | `484488a11009c34ba03812c1f39aee4d51d1f763ec3c576c9ca7f73b6ff2b7cc` |
| `public.pdb` | `fb520b8c504bd5ac7aa997f44f5d400e0f5c50bb7b07a699de607c6894f7b876` |
| `bases.dll` | `c1f84a3164ad7af787654d6b10951c4c7577962b5c39d775ffc8a59d3a5aeeed` |
| `bases.pdb` | `17adc53b46e0396ca9f5a7913fa5748a50f2943a487d1ec7721a9d86fe356631` |

`lib.cpp` is a library built without debug information, `use.cpp` calls it
and has some: `public.pdb` has only the decorated names of the library's
functions. Each of them ends in a call through a pointer, so that its code
does not show which registers it leaves alone, and each caller has registers
behind the arguments that a `switch` left there.

`same_a` and `same_b` are one function after linking. `sizes`, `large` and
`small` return a structure, `whole` takes one, `copy` a `__restrict` pointer,
`through` a pointer to a member, `fast` is `__vectorcall`, `logged` variadic,
and `Joined` has a virtual base, so that its constructor takes a flag its
name does not have.

`bases.cpp` too has no debug information; its classes have, from `bases_use.cpp`. `Both::right`, `Both::set`,
`Below::set` and `Shared::set` override functions of a second or a virtual base and are called with the address of
that base in the object, which their names do not say. `Only` has one table, and `Both::plain` is not virtual.
Read by `a_virtual_members_name_does_not_type_this`.

Read by the test `a_decorated_name_gives_a_prototype`; the names are also in the unit test of `src/types/decorated.rs`.
