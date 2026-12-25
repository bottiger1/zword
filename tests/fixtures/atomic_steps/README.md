# atomic_steps

`build.sh` builds `steps.c` into `steps.dll` (MSVC 19, `/O2`) and `steps.so`
(GCC 13, `-O2`). Every atomic operation stands there three times: on a member
of one object at a fixed address (`fixed_*`), of an element of a table at a
fixed address (`indexed_*`) and of an object behind a pointer (`through_*`),
with no use of its result, of the old value (`old_*`), of the new one
(`new_*`) and of its flags (`last`, `first`, `below`). `again` reads the
member once more after the operation, `from` stores a value computed from
another object, and `local_new` updates an object of the frame.
