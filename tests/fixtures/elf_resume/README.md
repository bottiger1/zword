# elf_resume

`resume.so` is built by `build.sh` from `resume.cpp` and `resume.s` with zig
0.17.1 (`zig c++ -target x86_64-linux-gnu -O2`, stripped). The build is
reproducible.

`resume.s` defines a hidden unwinder entry, so that the cleanup landing pads
of `cleaned_1` .. `cleaned_9` and `guarded` call it directly and the stripped
image keeps no name for it (`objdump` shows its calls as `run+0xb0`). Its
body ends in an indirect jump, as the real routine ends by installing
another frame's context, so no traversal of it shows that it does not
return. `guarded` has a catch pad as well as a cleanup.
