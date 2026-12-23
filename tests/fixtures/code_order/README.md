# code_order

`build.sh` builds `order.c` and `calls.c` into `order.dll` (MSVC 14.50,
`/O2 /GS- /MD`) and `order.so` (GCC 13, `-O2`, stripped).

The functions of `order.c` are about where code stands in the text: a tail
several jumps share, code of a loop that leaves it, tests that go on with the
next pass.

`loops.dll` and `loops.so` are `loops.c` and `calls.c` built the same way: loops
whose tests compilers move to the end of the body, a `for` with `continue`s, and
loops that are no `while` in the source either.

`conditions.dll` and `conditions.so` are `conditions.c` and `calls.c`: tests
with a load, a store or a choice between them, and a `switch` that does not
start at 0.
