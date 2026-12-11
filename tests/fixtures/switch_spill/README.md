# switch_spill

`spill.so` (built by `build.sh` with zig 0.17.1 for x86-64 Linux) holds
hand-written guarded dispatches that store a register in the dispatch
block: the zero-extended index (`spill_index`, 64-bit store;
`spill_index32`, 32-bit store) or the table base (`spill_base`). A store
writes no register, so each still reads as a switch of cases 0 to 6 with
the default case 999.
