# vtable_names

`build.sh` builds five images of `vtables.cpp` and `other.cpp`: `vtables.dll`
(MSVC 14.50, `/O2 /MD`), `vtables_mingw.dll` (MinGW GCC 13, stripped),
`vtables.so` (GCC 14, stripped), and `vtables_nortti.dll` and
`vtables_nortti.so`, built with `/GR-` and `-fno-rtti`.

Each `make_<class>` makes an object of one class and passes it to `keep`. The
constructors of Shape, Circle, Label, Button, Holder, Hidden and Inner are
inlined there, those of Left, Right and Both are not.

- `Button` holds a Shape at 0 and a Label at 0x10, each with its own table.
- `Both` holds a Left, a Right and one virtual Shape: at 0, 0x10 and 0x20 in
  the Itanium ABI. MSVC keeps virtual base offsets in a pointer of their own
  and puts the Shape at 0x30, where the table of the locator says so.
- Both files define a class `Hidden` in an anonymous namespace.
- `Inner` is a class of the function `make_local`.
