# caller_budget

`budget.so` (x86-64 ELF) is built by `build.sh` from `budget.cpp` with zig
0.17.1 (`zig c++ -O2`, hidden visibility, no runtime libraries, stripped).
It keeps its Itanium RTTI; the C++ runtime vtables it points to are
undefined. The build is reproducible. SHA-256
`7beb8265b8934196fbf5bf4a463e97c4bd5a6b5ee6761d9b304c27ce6311f33d`.

`poke` (0x2750) makes a virtual call through its parameter. Twenty relays
call it, each handing on its own parameter, and each relay is called by two
exported functions that each pass a new `Dog`: the class of `poke`'s
parameter rests on the summaries of 60 functions.
