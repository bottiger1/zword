// A float function of which GCC makes a copy without a prototype in the
// debug information (`scaled.isra.0`). Built by build.sh into
// copied_callee.so.
struct Tank {
    float level, limit, flow;
    int valves;
    int marks[4];
    int state;
};
#define API extern "C" __attribute__((visibility("default")))

static __attribute__((noinline)) float scaled(Tank *t, float by) {
    return t->limit * by + t->level;
}

// Returns nothing. RAX holds a stored number over the call.
API void fill(Tank *t, int k) {
    t->state = t->marks[k & 3] * 3;
    float level = scaled(t, t->flow);
    t->limit = level * level;
}
API void take(Tank *t, Tank *from, int k) {
    from->state = k * 5 + 1;
    if (scaled(t, 2) > 1) from->valves = k;
}
API void both(Tank *t, Tank *from) {
    from->state = t->valves * 7;
    from->level = scaled(t, from->flow);
}
