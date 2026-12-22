# caught_faults

`build.sh` builds `faults.cpp` and `callers.cpp` into `faults.dll` (MSVC
14.50, `/O2 /EHs /MD`) and `faults.so` (GCC 14, `-O2
-fnon-call-exceptions`, stripped).

The functions of `faults.cpp` make no call, and their loops have no end.

- `fill` writes on until the address is not mapped, and catches the fault:
  with `__except` in the DLL, with `catch (...)` in the ELF image, where a
  signal handler may throw. It returns.
- `fill_forward` ends in a jump to `fill`, and has no handler itself.
- `spin` has none, and never returns.

Each `use_<name>` calls one of them, then goes on to `report`.
