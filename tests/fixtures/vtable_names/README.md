# vtable_names

`build.sh` builds `vtables.dll` and the rest below. Five are images of `vtables.cpp` and `other.cpp`: `vtables.dll`
(MSVC 14.50, `/O2 /MD`), `vtables_mingw.dll` (MinGW GCC 13, stripped, not used by a test),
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

`proofs.so` (GCC 14, stripped) has `proofs.cpp`: classes whose vtables no
symbol names.

- `File`: its two destructors store its table.
- `Button`: one function stores its two tables into one object.
- `Node` is abstract. GCC writes 0 for its destructors, so its first slot is
  null, and the next holds `__cxa_pure_virtual`. Its constructor is not inlined.
- `Sum` derives from Node.
- `Plain`: only an inlined constructor stores its table.

`rows.so` (GCC 14, stripped) has `rows.cpp`, where a program's own data is all
of that as well and still no vtable. A row is a number, a `type_info` and
functions: `serial`'s two functions store the row's address, `quota` holds
`__cxa_pure_virtual`, the two rows of `pairs` go into one object, and the
address of `torch` goes where an object of a base of Torch was. Serial, Quota
and Pair have no virtual function. So without a symbol no Itanium table is
proven, and only `--readable` names one, as an assumption it states.

`registry.so` (stripped) and `registry_symbols.so` have `registry.cpp`: rows
of a number, a `type_info` and functions, which have the bytes of a vtable and
are none. Its functions store the address of a row's functions as a
constructor or a destructor stores a vtable's.
