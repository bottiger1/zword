// Calls through a table of functions whose stated prototypes the code can
// speak for or against: results of several widths, numbers of both.
#ifdef _MSC_VER
#define API extern "C" __declspec(dllexport)
#define NO_RETURN
extern "C" int _fltused = 0;
#else
#define NO_RETURN __attribute__((noreturn))
#define API extern "C" __attribute__((visibility("default")))
#endif

struct Meter;
struct Pair {
    float x, y;
};
// Returned in RAX and XMM0 by g++, in memory by MSVC.
struct Id {
    long long number;
    double weight;
};
// Passed in memory by g++, since a member is not aligned.
#pragma pack(push, 1)
struct Tight {
    char kind;
    double weight;
};
#pragma pack(pop)
// Passed by its address, since copying it is a call.
struct Noted {
    double weight;
    Noted(double w) : weight(w) {}
    Noted(const Noted &other) : weight(other.weight) {}
};
struct Table {
    int (*sum)(Meter *m, int i);
    float (*pick)(Meter *m, double x, int k);
    int (*at)(Meter *m, Pair p);
    union {
        int (*count)(Meter *m, int i);
        float (*size)(Meter *m, float x);
    } by;
    int (*get)(Meter *m, int i);
    int (*put)(Meter *m, float x);
    double (*level)(Meter *m);
    signed char (*sign)(Meter *m, int i);
    void (*reset)(Meter *m);
    Meter *(*next)(Meter *m);
    Id (*id)(Meter *m, int i);
    int (*tight)(Meter *m, Tight t, float x, double y);
    int (*noted)(Meter *m, Noted n, double y, float x);
    Pair (*two)(Meter *m, int i);
    float (*half)(Meter *m, float x);
    int (*many)(Meter *m, int a, int b, int c, int d, int e);
    NO_RETURN void (*fail)(Meter *m, int why);
    NO_RETURN int (*stop)(Meter *m, int why);
};
struct Meter {
    const Table *table;
    int id;
    float f;
    double d;
    short last;
};

API int total(Meter *m, int n) {
    int t = 0;
    for (int i = 0; i < n; i++)
        t += m->table->sum(m, i);
    return t;
}
API float pick_one(Meter *m, int k) { return m->table->pick(m, (double)m->f, k) + 1.0f; }
API int place(Meter *m) {
    Pair p = {1.0f, 2.0f};
    return m->table->at(m, p) + 1;
}
API float by_size(Meter *m, float x) { return m->table->by.size(m, x) * 2.0f; }
API int tail_get(Meter *m) { return m->table->get(m, 2); }
API int get_more(Meter *m) { return m->table->get(m, 2) + 1; }
API int put_twice(Meter *m, float x) { return m->table->put(m, x + x) + 1; }
API int put_given(Meter *m, float x) { return m->table->put(m, x) + 1; }
API double level_more(Meter *m) { return m->table->level(m) + 1.0; }
API double tail_level(Meter *m) { return m->table->level(m); }
// One byte, extended to the two that are stored.
API int keep_sign(Meter *m) {
    m->last = m->table->sign(m, 7);
    return 1;
}
// Of a sum of ints one byte is stored.
API int keep_low(Meter *m, unsigned char *to, int n) {
    *to = (unsigned char)(m->table->sum(m, 1) + n);
    return 1;
}
API int reset_all(Meter *m) {
    m->table->reset(m);
    return m->id;
}
API Meter *next_of(Meter *m) { return m->table->next(m); }
API Meter *next_kept(Meter *m) {
    Meter *next = m->table->next(m);
    m->id = 1;
    return next;
}
API double id_sum(Meter *m) {
    Id id = m->table->id(m, 1);
    return id.weight + (double)id.number;
}
API int pass_tight(Meter *m) {
    Tight t = {1, m->d};
    return m->table->tight(m, t, m->f, m->d) + 1;
}
API int pass_noted(Meter *m) { return m->table->noted(m, Noted(m->d), m->d, m->f) + 1; }
// Both floats come in one register.
API float halves(Meter *m) {
    Pair p = m->table->two(m, 1);
    return m->table->half(m, p.x) + m->table->half(m, p.y);
}
API int pass_many(Meter *m, int a, int b, int c) { return m->table->many(m, 7, 8, c, m->id, 9) + 1; }
// A call that does not come back, for g++: no return of the function follows,
// and that of the next one is not its own.
API float pick_or_fail(Meter *m, int k) {
    if (k < 4)
        return m->f;
    m->table->fail(m, 3);
    return 0.0f;
}
API void mark_one(Meter *m) { m->id = 1; }
API float pick_or_stop(Meter *m, int k) {
    if (k < 4)
        return m->f;
    m->table->stop(m, 3);
    return 0.0f;
}
API void mark_two(Meter *m) { m->id = 2; }
API Meter *next_or_stop(Meter *m, Meter *next) {
    if (next)
        return next;
    m->table->stop(m, 3);
    return 0;
}
API void mark_three(Meter *m) { m->id = 3; }
// Two calls of one member: only the second result is returned.
API int get_twice(Meter *m, int i) {
    m->table->get(m, 1);
    return m->table->get(m, i);
}
