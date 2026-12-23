# atomic_kept

`build.sh` builds `kept.c` into `kept_O1.so`, `kept_O2.so` (GCC 13, stripped)
and `kept.dll` (MSVC 19, `/O2`): atomic operations beside plain stores of the
same bytes, in slots of the frame, and with operands a compiler or zword may
write in another way. Each function holds one operation; `again` holds a
volatile written back as it was.
