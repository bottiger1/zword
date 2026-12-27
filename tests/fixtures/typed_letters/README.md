# typed_letters

`letters.cpp` built by `build.sh`: `letters.so` by g++ 13 (`-O2`, DWARF). Synthetic names only; never run.
SHA-256 `11e54cd6807449ba454b79725b36c10db9e9ce22b223ddde0e8d8d5ba0b8afaf`.

Calls through the PLT to functions of the image itself: with letters outside ASCII in the name (one of
which is another function's name without them), and to instances of a template.
Read by the test `a_call_through_the_plt_names_the_whole_function`.
