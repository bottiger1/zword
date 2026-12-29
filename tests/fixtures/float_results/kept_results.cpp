// Functions that hold an int in EAX over calls that write XMM0 and leave EAX
// alone, and functions that return a float some paths make in other ways.
// Built by build.sh into kept_results.dll and kept_results.so.
#ifdef _MSC_VER
extern "C" int _fltused = 0;
#define API extern "C" __declspec(dllexport)
#define APART static __declspec(noinline)
#else
#define API extern "C"
#define APART static __attribute__((noinline))
#endif

struct Tank {
    float level;
    float inflow;
    float loss;
    int valves;
    unsigned short state;
    unsigned short marks[3];
    int steps[4];
    double volume;
};

int rounds;
float limit;

APART float filled(Tank *t, int k) {
    rounds++;
    return t->inflow * 3 - (float)k;
}
APART float drained(float x) {
    rounds ^= 5;
    return x * 0.5f + 1;
}
APART void refill(Tank *t) {
    t->level = t->inflow + 1.5f;
    rounds++;
}
APART int chosen(int k) {
    rounds += k;
    return (rounds & 3) - 1;
}
APART float decoded(const unsigned short *h) {
    if ((*h & 0x7fff) == 0x7c00) return 65504.0f;
    return (float)(*h & 0x3ff) * 0.5f;
}
APART float squared(const float *v) { return v[0] * v[0] + v[1] * v[1]; }

// The count is loaded for the comparison and stays in EAX over whichever of
// the two calls runs.
API int open_valves(Tank *t, int k) {
    int count = t->valves;
    float level = count > 4 ? drained(t->level) : filled(t, k);
    if (level > 1) rounds++;
    return count;
}

// The result of `chosen` stays in EAX over the call on one path.
API int choose_and_refill(Tank *t, int k) {
    int result = chosen(k);
    if (t->level > limit) refill(t);
    if (t->inflow > 0) rounds++;
    return result;
}

// The array's address goes to the last call: its elements are in the home
// space.
API float marked(Tank *t) {
    if (!(t->state & 0x100)) return 0;
    float v[2];
    v[0] = decoded(t->marks);
    v[1] = decoded(t->marks + 1);
    return squared(v);
}

// Two paths load an int into XMM1 and share its conversion.
API double measured(Tank *t, int k) {
    if (t->state & 0x100) return 0;
    if (t->level > 50.0f) return t->steps[k & 3];
    if (t->inflow > 2.0f) return t->valves;
    return t->volume * 2;
}

APART int graded(Tank *t) {
    rounds = rounds * 3 + t->valves;
    limit = t->level + 1;
    return rounds & 7;
}
APART double poured(Tank *t, int k) {
    rounds = rounds * 5 + k;
    return t->volume + rounds;
}
APART double spilled(double x) {
    rounds = rounds * 7 + 1;
    return x * rounds;
}

// The volatile read leaves a number in XMM0 beside the result, as `graded`
// does where the read is not made.
API int read_beside(Tank *t) {
    int grade = graded(t);
    if (grade > 3) (void)*(volatile float *)&limit;
    return grade;
}

// Both calls leave a number in XMM0, which the store reads, and other work in
// EAX: XMM0 holds the result.
API double pour_either(Tank *t, int k) {
    double v = k > 4 ? spilled(t->volume) : poured(t, k);
    t->volume = v;
    return v;
}

APART int tallied(int k) {
    rounds = rounds * 9 + k;
    return rounds & 15;
}

// Both calls leave a number in XMM0, which the store reads. The result is in
// EAX, which calls set after it.
API int settled(Tank *t, int k) {
    double v = k > 4 ? spilled(t->volume) : poured(t, k);
    t->volume = v;
    if (t->inflow == 0) {
        int grade = graded(t);
        limit = 0;
        return grade;
    }
    return tallied(k);
}
