// Calls through a table of functions whose stated prototypes the code can
// speak for or against: results of several widths, numbers of both.
#ifdef _MSC_VER
#define API extern "C" __declspec(dllexport)
extern "C" int _fltused = 0;
#else
#define API extern "C" __attribute__((visibility("default")))
#endif

struct Meter;
struct Pair {
    float x, y;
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
