# code_order

`build.sh` builds `order.c` and `calls.c` into `order.dll` (MSVC 14.50,
`/O2 /GS- /MD`) and `order.so` (GCC 13, `-O2`, stripped).

The functions of `order.c` are about where code stands in the text: a tail
several jumps share, code of a loop that leaves it, tests that go on with the
next pass.
