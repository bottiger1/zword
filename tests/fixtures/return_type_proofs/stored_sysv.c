/* A value stored and returned: GCC and clang move it to EAX for the
   return alone, which they never do in a function that returns nothing. */
#define EXPORT __attribute__((visibility("default")))
EXPORT int poke(int *p, int v) { *p = v; return v; }
EXPORT long keep(long *p, long v) { p[1] = v; return v; }
