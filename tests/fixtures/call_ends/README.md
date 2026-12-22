# call_ends

`build.sh` builds four images of `callers.cpp` and `callees.cpp`:
`ends_mt.dll` (MSVC 14.50, `/O2 /EHs /MT`: the C++ runtime is in the image),
`ends_md.dll` (`/MD`: it is imported), `ends_mingw.dll` (MinGW GCC 13, `-O2`,
stripped) and `ends.so` (GCC 14, `-O2`, stripped).

Each `use_<name>` calls the function `<name>` when its value is negative, then
goes on to `report`. The callees are in another file and are not declared
`noreturn`, so the compiler keeps code after every call.

- Never return: `fail` (throws), `fail_twice` (calls it), `fail_guarded`
  (calls it with a destructor to run on the way), `quit` (`ExitProcess`, or
  `exit`), `fail_runtime` (a runtime function that ends the process).
- Return: `fail_if` (throws on one path), `caught` and `caught_call` (a throw
  inside a try), `caught_forward` and `caught_call_forward` (jump to those
  and have no handler themselves), `raise_continuable` (a handler may continue
  the exception), `raise_other` (a code whose meaning is not known) and
  `kill` (ends the process it is given).

In the MSVC images `fail_guarded` has a handler record of the C++ runtime. That
only its destructor runs there is not proven, so a call of it is shown as
returning.
