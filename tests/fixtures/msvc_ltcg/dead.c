/* zword fixture: local functions with one dead parameter (first, in the
   middle, last), built with link-time code generation. No live parameter
   keeps its register for the whole function: each is passed to a call or
   moved before one. The PDB lists the dead parameter's record last.
   Synthetic names only. */
enum tier { TIER_LOW, TIER_MID, TIER_TOP };
enum gait { GAIT_STILL, GAIT_SLOW, GAIT_FAST };
int bias;
__declspec(noinline) int drain(int v) { return v ^ bias; }

static __declspec(noinline) int dead_first(int unused, enum tier t, enum gait g) {
    int r = drain((int)g);
    if (g == GAIT_SLOW) r += 3;
    r += drain((int)t * 2);
    if (t == TIER_TOP) r += 7;
    return r;
}
static __declspec(noinline) int dead_middle(enum tier t, int unused, enum gait g) {
    int r = drain((int)g);
    if (g == GAIT_FAST) r += 11;
    r += drain((int)t * 2);
    if (t == TIER_MID) r += 5;
    return r;
}
static __declspec(noinline) int dead_last(enum tier t, enum gait g, int unused) {
    int r = drain((int)g);
    if (g == GAIT_FAST) r += 13;
    r += drain((int)t * 2);
    if (t == TIER_LOW) r += 9;
    return r;
}
/* One type for all three: only registers can pair the records. */
static __declspec(noinline) int dead_same(int a, int unused, int c) {
    int r = drain(c);
    if (c == 4) r += 17;
    r += drain(a * 2);
    if (a == 6) r += 19;
    return r;
}

__declspec(dllexport) int use_first(void) { return dead_first(0, TIER_MID, GAIT_FAST) + dead_first(7, TIER_TOP, GAIT_SLOW); }
__declspec(dllexport) int use_middle(void) { return dead_middle(TIER_MID, 0, GAIT_FAST) + dead_middle(TIER_TOP, 7, GAIT_SLOW); }
__declspec(dllexport) int use_last(void) { return dead_last(TIER_MID, GAIT_FAST, 0) + dead_last(TIER_TOP, GAIT_SLOW, 7); }
__declspec(dllexport) int use_same(void) { return dead_same(1, 0, 4) + dead_same(6, 7, 2); }
