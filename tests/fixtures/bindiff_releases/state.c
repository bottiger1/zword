/* Three builds of a library that names its exports: each function has a change
   at level 1 that level 2 has as it is, and writes to a variable. The first
   value of `moved` is another at level 2, `steady` and `unset` are the same in
   all three. gcc says the size of each variable, cl does not. All call a
   function without a name. */
#ifdef _MSC_VER
#define EXPORT __declspec(dllexport)
#define NOINLINE __declspec(noinline)
#else
#define EXPORT
#define NOINLINE __attribute__((noinline))
#endif
#define F EXPORT NOINLINE
EXPORT long steady = 3;
EXPORT long unset;
#if LEVEL >= 2
EXPORT long moved = 9;
#else
EXPORT long moved = 5;
#endif
F int say(long v) { return v ^ 0x55; }
NOINLINE static long helper(long v) {
    long s = 0;
    for (long i = 0; i < v; i++) s ^= v + i * 7;
    return s;
}
F long w_steady(long *p) {
#if LEVEL >= 1
    if (p[3] == 77) return say(p[1]);
#endif
    steady += p[2];
    return helper(p[1]) + p[2];
}
F long w_unset(long *p) {
#if LEVEL >= 1
    if (p[3] == 77) return say(p[1]);
#endif
    unset ^= p[2];
    return helper(p[1]) + p[2];
}
F long w_moved(long *p) {
#if LEVEL >= 1
    if (p[3] == 77) return say(p[1]);
#endif
    moved -= p[2];
    return helper(p[1]) + p[2];
}
