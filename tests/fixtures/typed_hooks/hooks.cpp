// Tables written between their load and the call, and indices of which the
// code does not say what array they are of.
#ifdef _MSC_VER
#define API extern "C" __declspec(dllexport)
#define KEPT __declspec(noinline)
#else
#define API extern "C" __attribute__((visibility("default")))
#define KEPT __attribute__((noinline))
#endif
typedef long long i64;
typedef unsigned long long u64;

struct Shape {
    int id;
    virtual int area(int);
    virtual int scale(int);
};
typedef int (*Entry)(Shape *, int);
extern "C" Entry hook[4];
Entry hook[4];
KEPT void remake(Shape *shape, int k) {
    if (k > 3) *(Entry **)shape = hook;
    shape->id = k;
}
API int after_call(Shape *shape, int k) {
    Entry *table = *(Entry **)shape;
    remake(shape, k);
    return table[1](shape, k) + 1;
}
API int after_store(Shape *shape, Shape *other, int k) {
    Entry *table = *(Entry **)shape;
    *(Entry **)other = hook;
    return table[1](shape, k) + 1;
}
API int after_one_way(Shape *shape, int k) {
    Entry *table = *(Entry **)shape;
    if (k & 1) remake(shape, k);
    return table[1](shape, k) + 1;
}
API int in_loop(Shape *shape, int k) {
    Entry *table = *(Entry **)shape;
    int sum = 0;
    for (int i = 0; i < k; i++) sum += table[1](shape, i);
    return sum;
}
KEPT int number(int k) { return hook[k & 3] ? k * 5 : 3; }
API int as_argument(Shape *shape, int k) {
    Entry *table = *(Entry **)shape;
    return table[1](shape, number(k)) + 1;
}
API int plain_call(Shape *shape, int k) { return shape->scale(k) + 1; }

// `high[i - 8]` is `low[i]`.
struct Halves {
    int n;
    int low[8];
    int high[8];
    int end;
};
KEPT int look(int v) { return v * 7 ^ (v >> 3); }
API int by_switch(Halves *h, int i) {
    switch (i) {
    case 8:
    case 9:
    case 10:
    case 12: return look(h->high[i - 8]);
    case 1: return 3;
    }
    return 0;
}
API int by_mask(Halves *h, int i) {
    i = (i & 7) | 8;
    return look(h->high[i - 8]) + i;
}
API int by_byte(Halves *h, signed char i) {
    if (i < 8) return 0;
    return look(h->high[i - 8]);
}
API int by_memory(Halves *h, int *q) {
    if (*q < 8) return 0;
    return look(h->high[*q - 8]);
}
API int by_nothing(Halves *h, i64 i) { return h->high[i - 8] * 3; }
API int by_low_mask(Halves *h, i64 i) { return h->low[i & 7] * 3; }

// No other array has such a member.
struct Alone {
    i64 n;
    int low[8];
    double high[8];
    char text[16];
};
API int alone(Alone *a, i64 i) { return a->low[i] * 3; }

// The code adds to `k` as to a pointer.
struct Grid {
    int n;
    unsigned char cells[8][3];
};
API void clear_cell(Grid *g, u64 i, int j, u64 k) { g->cells[i + 1][k - 1] = 0; }
API int read_cell(Grid *g, u64 i, int j, u64 k) { return g->cells[i + 1][k] + g->n; }

int Shape::area(int k) { return k * id; }
int Shape::scale(int k) { return k + id; }
Shape shape;
extern "C" int _fltused = 0;
