// An int held in RAX over calls of functions that return a float in XMM0,
// whose results one place reads. Built by build.sh into held_results.dll
// (MSVC) and held_results.so (GCC, with debug information).
#ifdef _MSC_VER
#define API extern "C" __declspec(dllexport)
#define APART static __declspec(noinline)
extern "C" int _fltused = 0;
#else
#include <math.h>
#define API extern "C" __attribute__((visibility("default")))
#define APART static __attribute__((noinline))
#endif

struct Tank {
    float level, limit, flow;
    int valves;
    float gauges[4];
    int marks[4];
    double depth;
    int state, alarm;
};

int readings;

APART float drained(Tank *t) {
    readings++;
    return t->level * 0.5f + 1;
}
APART float filled(Tank *t, int k) {
    readings++;
    return t->limit * 3 - (float)k;
}
APART void note(Tank *t) { t->valves++; }
APART void open_one(Tank *t) {
    if (t->valves & 1) note(t);
    t->alarm++;
}
APART void open_all(Tank *t) {
    for (int i = 0; i < 4; i++) t->marks[i] += t->valves;
    t->alarm++;
    t->state ^= t->valves;
    t->gauges[1] = t->level * t->limit;
    t->gauges[2] = t->level + t->limit;
    t->gauges[3] = t->level - t->limit;
}
APART void vent(Tank *t) {
    t->limit = t->level * 0.5f;
}
APART int marked(Tank *t, int k) {
    t->gauges[2] = t->gauges[0] * 0.25f + (float)(k & 7);
    return t->marks[k & 3];
}

// The count is an argument of one of the two calls and the result.
API int count_valves(Tank *t, int k) {
    int count = t->valves;
    float level = k & 1 ? filled(t, count) : drained(t);
    if (level < t->limit) t->state = 2;
    open_one(t);
    return count;
}

// The same with an early return.
API int count_unless(Tank *t, int k, int unused, float most) {
    int count = t->valves;
    float level = k & 1 ? filled(t, count) : drained(t);
    if (level < t->limit) t->state = 2;
    if (t->level > most) return count;
    open_all(t);
    return count;
}

// Over two pairs of calls and the jump to a third function.
API int count_twice(Tank *t, int k) {
    int count = marked(t, k);
    float level = k & 1 ? filled(t, k) : drained(t);
    t->flow = level + 1;
    float other = count > 1 ? filled(t, t->alarm) : drained(t);
    t->level += other;
    vent(t);
    return count;
}

// Alone and before a jump.
API void open_valves(Tank *t) {
    note(t);
    open_all(t);
    open_one(t);
}
API void vent_twice(Tank *t) {
    vent(t);
    note(t);
    vent(t);
}

// Returns nothing. The other call returns an int and leaves a float in XMM0.
API void settle(Tank *t, int k) {
    int full = t->state == 1;
    float level = 0;
    if (full) level = filled(t, k);
    else marked(t, k);
    if (full) t->level += level;
}

// The same with a loop before the end.
API void settle_marks(Tank *t, int k) {
    int full = t->state == 1;
    float level = 0;
    if (full) level = filled(t, k);
    else marked(t, k);
    for (int i = 0; i < (k & 7); i++) t->marks[i & 3] += i;
    if (full) t->level += level;
}

#ifndef _MSC_VER
// What `floor` of another library does with RAX is not known here.
APART float rounded(Tank *t) {
    return (float)floor(t->depth) + t->level;
}
API int count_rounded(Tank *t, int k) {
    int count = t->valves;
    float level = k & 1 ? rounded(t) : filled(t, k);
    t->flow = level + 1;
    return count;
}
#endif
