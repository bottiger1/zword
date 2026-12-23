# atomic_tails

`build.sh` builds `tails.c` into `tails.so` and
`tails_o2.so` (GCC 13, `-O1` and `-O2`, stripped): ends of
functions with an atomic operation, which the text prints more than once. `operands.c`
gives `operands.so` (`-O2`): operations whose operands come from memory.
