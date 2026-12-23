# atomic_kept

`build.sh` builds `kept.c` into `kept_O1.so`, `kept_O2.so` (GCC 13, stripped)
and `kept.dll` (MSVC 19, `/O2`): atomic operations beside plain stores of the
same bytes, in slots of the frame, and with operands a compiler or zword may
write in another way. Each function holds one operation; `again` holds a
volatile written back as it was.

`reread.c` gives `reread_O1.so`, `reread_O2.so`, `reread_O1.dll` and
`reread_O2.dll`: a load in front of an operation whose value is used behind
it, from the same memory or through a pointer that may name it, and two
functions whose source does read the memory again.
