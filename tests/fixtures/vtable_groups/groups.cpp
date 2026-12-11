// Vtable groups whose tables follow one another, and data after them. See
// README.md.
#define EXPORT extern "C" __attribute__((visibility("default")))

struct A {
    virtual int a() const;
    int x = 1;
};
struct B {
    virtual int b() const;
    int y = 2;
};
int A::a() const { return x + 11; }
int B::b() const { return y + 12; }

// N has a virtual base: its tables are not taken as one group.
struct V {
    virtual int v() const;
    int w = 4;
};
int V::v() const { return w + 16; }
struct N : A, B, virtual V {
    int a() const override;
    int b() const override;
    virtual int n() const;
    int u = 5;
};
int N::a() const { return u * 17 + x; }
int N::b() const { return u * 18 + y; }
int N::n() const { return u * 19 - x; }

// M's group: its primary table (a, m), then the table for its B at 0x10,
// the last vtable of the image; static data holding function addresses
// follows it.
struct M : A, B {
    int a() const override;
    int b() const override;
    virtual int m() const;
    int z = 3;
};
int M::a() const { return z * 13 + x; }
int M::b() const { return z * 14 + y; }
int M::m() const { return z * 15 - x; }

static M mobj;
static N nobj;
static int twin(const int *p) { return p[6] * 23 + 4; }
static int twin2(const int *p) { return p[2] * 24 + 5; }
static int (*const after_m[])(const int *) = {twin, twin2};
static int (*const *volatile keep)(const int *) = after_m;

EXPORT A *make(int i) { return i ? static_cast<A *>(&nobj) : &mobj; }
EXPORT int run(A *p, B *q, int i) { return p->a() + q->b() + keep[i](&i); }
