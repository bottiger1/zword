# elf_resume_guard

`guard.so` is built by `build.sh` from `guard.cpp` with g++ 13.3.0 (`-O2
-fstack-protector-all`, no standard library, stripped). Its imports are not
defined.

`single_1` .. `single_9` and `inner_1` .. `inner_9` have a stack canary and
cleanups that end in `_Unwind_Resume`. The cold part of `single_1` ends in a
call of `__stack_chk_fail` that the cold part of `inner_1` follows, and so on:
the first one keeps the exception object in `rbx`, where the second one has
the address of an object that it passes to `note`. `note` returns.
