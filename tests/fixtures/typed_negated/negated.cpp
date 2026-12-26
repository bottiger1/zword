// Negations and products of signed integers that the source computes with
// unsigned ones, so that every input has a result: a negated INT_MIN, a
// product over the end of `int`; and parameters whose signed type has a name
// that only the debug information explains.
#ifdef _MSC_VER
#define NI static __declspec(noinline)
#define EX extern "C" __declspec(dllexport)
#else
#define NI static __attribute__((noinline, noclone))
#define EX extern "C" __attribute__((visibility("default")))
#endif
typedef unsigned int u32;
typedef long long i64;
typedef unsigned long long u64;

struct Cell {
    int key;
    int step;
    u32 mark;
    i64 total;
};
int g_seen;

NI void act(Cell *c, int k) { c->key += k; g_seen ^= k; }
NI int look(int k, Cell *c) { g_seen += k; return c->step ^ k; }

// 0 - k: returned, passed, stored, kept, and inside a sum.
EX int neg_back(int k) { return (int)(0u - (u32)k); }
EX void neg_given(Cell *c, int k) { act(c, (int)(0u - (u32)k)); }
EX void neg_stored(Cell *c, int k) { c->step = (int)(0u - (u32)k); }
EX int neg_member(Cell *c) { return (int)(0u - (u32)c->step); }
EX int neg_kept(Cell *c, int k) {
    int n = (int)(0u - (u32)k);
    act(c, n);
    return look(n, c);
}
EX int neg_sum(Cell *c, int k) { return (int)((0u - (u32)c->key) - (u32)k); }
EX i64 neg_long(Cell *c, i64 k) {
    c->total = (i64)(0ull - (u64)k);
    return (i64)(0ull - (u64)c->mark - (u64)k);
}
EX int neg_result(Cell *c, int k) { return (int)(0u - (u32)look(k, c)); }
// A difference that is no negation: the source may have it signed.
EX int one_less(int k) { return 1 - k; }

template <class T> struct Val {
    typedef int value;
    typedef i64 wide;
    typedef short low;
    typedef T same;
};
struct Host {
    typedef int count;
    enum Kind { A, B, C = 0x7fffffff };
};
namespace deep {
typedef int num;
template <class T, class U> struct Two {
    typedef typename Val<U>::value first;
};
}

// A parameter of such a type is multiplied, shifted, added to, negated.
EX void mul_value(Val<int &>::value v, int *p) { *p = (int)((u32)v * 3); }
EX void mul_wide(Val<char>::wide v, i64 *p) { *p = (i64)((u64)v * 5); }
EX void mul_low(Val<char>::low v, int *p) { *p = v * 3; }
EX void mul_same(Val<int>::same v, u32 *p) { *p = (u32)v * 7; }
EX void mul_unsigned(Val<u32>::same v, u32 *p) { *p = v * 7; }
EX void mul_two(deep::Two<int, Val<int &> >::first v, int *p) {
    *p = (int)((u32)v * 9);
}
EX void mul_count(Host::count v, int *p) { *p = (int)((u32)v * 11); }
EX void mul_num(deep::num v, u32 *p) { *p = (u32)v * 13; }
EX void mul_kind(Host::Kind v, u32 *p) { *p = (u32)v * 3; }
EX void mul_const(const Val<int &>::value v, int *p) { *p = (int)((u32)v * 17); }
EX void shift_value(Val<int &>::value v, u32 *p) { *p = (u32)v << 5; }
EX void shift_plain(int v, u32 *p) { *p = (u32)v << 6; }
EX u32 add_value(Val<int &>::value v, u32 *p) {
    u32 n = (u32)v + 7;
    *p = n;
    return n >> 3;
}
EX int less_value(Val<int &>::value v, int *p) {
    if ((int)((u32)v + 7) < 3) return *p;
    return v;
}
EX void neg_value(Val<int &>::value v, int *p) { *p = (int)(0u - (u32)v); }
EX int half_value(Val<int &>::value v) { return v / 2; }

// The same types as a member, a global, a result and another function's
// parameter.
struct Bag {
    Val<int &>::value first;
    Host::count second;
    Val<char>::wide third;
};
Host::count g_count = 3;
NI Val<int &>::value ask(Host::count n) { return g_seen ^= n; }
EX void bag_value(Bag *b, u32 *p) {
    p[0] = (u32)b->first * 3;
    p[1] = (u32)b->second * 5;
    *(u64 *)(p + 2) = (u64)b->third * 7;
}
EX void bag_neg(Bag *b) {
    b->first = (int)(0u - (u32)b->first);
    b->second = (int)(0u - (u32)g_count);
}
EX Host::count ask_neg(Bag *b, int k) {
    return (int)(0u - (u32)ask((int)((u32)b->second * 3 - (u32)k)));
}
EX void ask_mul(Bag *b, u32 *p) { *p = (u32)ask(b->first) * 9; }
