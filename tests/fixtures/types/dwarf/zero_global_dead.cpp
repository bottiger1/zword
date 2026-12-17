// See zero_global_live.c; built with -g. A static C++ function of the same
// plain name that nothing uses: --gc-sections removes it.
__attribute__((noinline, used)) static long fetch(long a, long b) { return a - b; }
