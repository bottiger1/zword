// Structures by value in calls through pointers and virtual functions, for
// tests/received_numbers.rs; built by build.sh. Under System V one of more
// than 16 bytes is copied to the stack, and no register says so.
#define API extern "C" __attribute__((visibility("default")))

struct Big { long a, b, c; };
struct Two { long a, b; };
struct Table;

struct Actor {
    virtual int only(Big big);
    virtual int beside(Two two, Big big);
    virtual int before(Big big, int last);
    virtual int small(Two two, int last);
    virtual int nine(double a, double b, double c, double d, double e, double f, double g,
                     double h, double i);
    int used;
};

struct Table {
    int (*only)(Table *t, Big big);
    int (*beside)(Table *t, Two two, Big big);
    int (*before)(Table *t, Big big, int last);
    int (*small)(Table *t, Two two, int last);
    int used;
};

API int member_only(Table *t, const Big *b) { return t->only(t, *b) + 1; }
API int member_beside(Table *t, const Big *b, const Two *w) { return t->beside(t, *w, *b) + 1; }
API int member_before(Table *t, const Big *b) { return t->before(t, *b, 7) + 1; }
API int member_small(Table *t, const Two *w) { return t->small(t, *w, 7) + 1; }
API int virtual_only(Actor *t, const Big *b) { return t->only(*b) + 1; }
API int virtual_beside(Actor *t, const Big *b, const Two *w) { return t->beside(*w, *b) + 1; }
API int virtual_before(Actor *t, const Big *b) { return t->before(*b, 7) + 1; }
API int virtual_small(Actor *t, const Two *w) { return t->small(*w, 7) + 1; }

__attribute__((noinline)) int Actor::only(Big big) { return used + (int)big.c; }
__attribute__((noinline)) int Actor::beside(Two two, Big big) { return used + (int)(two.b - big.c); }
__attribute__((noinline)) int Actor::before(Big big, int last) { return used - (int)big.b * last; }
__attribute__((noinline)) int Actor::small(Two two, int last) { return used ^ (int)two.a ^ last; }
// The ninth number is on the stack.
API int virtual_nine(Actor *t, double x) { return t->nine(x, x, x, x, x, x, x, x, 2.0) + 1; }
__attribute__((noinline)) int Actor::nine(double a, double b, double c, double d, double e,
                                          double f, double g, double h, double i) {
    return used + (int)(a * b + c * d - e * f + g * h - i);
}
API int sum(Actor *t) { return t->used; }
