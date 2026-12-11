// Vtable pointers a class's RTTI places: at the start, at a second base,
// and in a virtual base (whose offset is not fixed). See README.md.
#ifdef _MSC_VER
#define EXPORT extern "C" __declspec(dllexport)
#define NOINLINE __declspec(noinline)
#else
#define EXPORT extern "C" __attribute__((visibility("default")))
#define NOINLINE __attribute__((noinline))
#endif

struct A {
    virtual int f();
    int a = 1;
};
struct B {
    virtual int g();
    int b = 2;
};
// C's tables: one at 0 (A's place), one at B's place.
struct C : A, B {
    int f() override;
    int g() override;
    int c = 3;
};
int A::f() { return a + 5; }
int B::g() { return b + 6; }
// Both read the vtable pointer of the other subobject.
int C::f() { return static_cast<B *>(this)->g() + c; }
int C::g() { return static_cast<A *>(this)->f() * c; }

struct V {
    virtual int v();
    int x = 4;
};
// W's table for V sits where V is in a complete W: another class derived
// from W places V elsewhere.
struct W : virtual V {
    virtual int w();
    int y = 5;
};
int V::v() { return x - 1; }
int W::w() { return v() + y; }
struct X : W {
    int z = 6;
};

static C cobj;
static X xobj;
EXPORT A *make_c() { return &cobj; }
EXPORT W *make_w() { return &xobj; }
EXPORT int run(A *p, W *q) { return p->f() + q->w(); }
