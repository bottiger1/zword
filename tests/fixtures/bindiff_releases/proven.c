/* Three builds of a library that names its exports alone: p_same has a change
   at level 1 that level 2 has as it is; p_more has one more at level 2. Both
   call a function without a name. */
#define F __attribute__((noinline))
extern int say(long);
long state = 3;
F static long helper(long v) {
    long s = 0;
    for (long i = 0; i < v; i++) s ^= state + i * 7;
    return s;
}
F long p_same(long *p) {
#if LEVEL >= 1
    if (p[3] == 77) return say(p[1]);
#endif
    return helper(p[1]) + p[2];
}
F long p_more(long *p) {
#if LEVEL >= 1
    if (p[3] == 77) return say(p[1]);
#endif
#if LEVEL >= 2
    return helper(p[1]) | p[2];
#else
    return helper(p[1]) & p[2];
#endif
}
