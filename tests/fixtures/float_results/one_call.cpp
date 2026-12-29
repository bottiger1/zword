// An int held in RAX over one call of a function that returns a float in
// XMM0 and never writes RAX. Built by build.sh into one_call.dll.
#define API extern "C" __declspec(dllexport)
#define APART static __declspec(noinline)
extern "C" int _fltused = 0;

struct Tank {
    float level, limit, flow;
    int valves;
    int marks[4];
    int state, alarm;
};

int readings;

APART float drained(Tank *t) { return t->limit * 3; }
APART float leaked(Tank *t, int k) { return (float)(t->marks[k & 3] * 3); }
APART int counted(Tank *t, int k) { return t->valves + k; }
APART void note(Tank *t) { t->valves++; }
APART void open_one(Tank *t) {
    if (t->valves & 1) note(t);
    t->alarm++;
}

// The result is held over the call alone.
API int count_once(Tank *t, int, int k) {
    int count = counted(t, k);
    float level = drained(t);
    if (level > 1) readings++;
    return count;
}

// And over one of a function that returns nothing.
API int count_noted(Tank *t, int, int k) {
    int count = counted(t, k);
    t->level += drained(t);
    open_one(t);
    return count;
}

// A call whose result is not used stands on the other path.
API int count_either(Tank *t, int k, int m) {
    int count = counted(t, m);
    int closed = t->state == 1;
    float level = 0;
    if (closed) level = drained(t);
    else counted(t, k);
    if (closed) t->level += level;
    open_one(t);
    return count;
}

// Returns nothing. RAX holds at the end what `leaked` computed its float
// from.
API void drain(Tank *t, int k) {
    t->level += leaked(t, k);
    float level = drained(t);
    if (level > 1) readings++;
}
