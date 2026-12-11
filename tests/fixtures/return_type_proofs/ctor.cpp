#include <new>
// MSVC x64 constructors and destructors: what RAX holds at their returns
// and whether callers read it.
#define EXPORT __declspec(dllexport)
#define NOINLINE __declspec(noinline)
struct Base {
    int a, b;
    NOINLINE Base(int x) : a(x), b(x + 1) {}
    NOINLINE ~Base() { a = 0; }
    virtual int get() { return a; }
};
struct Derived : Base {
    double d;
    NOINLINE Derived(int x, double y) : Base(x), d(y) {}
    int get() override { return a + (int)d; }
};
struct Plain {
    int v[4];
    NOINLINE Plain() { for (int i = 0; i < 4; i++) v[i] = i; }
    NOINLINE void set(int x) { v[0] = x; }
};
extern "C" EXPORT int make_on_stack(int x) {
    Derived d(x, 2.5);
    return d.get();
}
extern "C" EXPORT Base *make_in_place(void *mem, int x) {
    return new (mem) Derived(x, 1.0);
}
extern "C" EXPORT int plain_sum() {
    Plain p;
    p.set(7);
    return p.v[0] + p.v[3];
}

