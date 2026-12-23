/* Two builds of a library that names its exports alone. A static function is
   gone from the second, and a new exported one of the same form is called in
   its place. */
#define F __attribute__((noinline))
int state = 3;
F int base1(int v) { state += v * 3; return state; }
F int base2(int v) { state ^= v * 5; return state; }
#if LEVEL < 2
F static int gone(int v) {
    if (v > 9) return base1(v + 40) * 13;
    return base2(v - 8);
}
#define CALLED gone
#else
F int fresh_export(int v) {
    if (v > 9) return base1(v + 41) * 13;
    return base2(v - 8);
}
#define CALLED fresh_export
#endif
int caller(int v) { return CALLED(v) + base1(v); }
