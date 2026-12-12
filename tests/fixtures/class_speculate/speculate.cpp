// Speculative devirtualization: g++ -O2 inlines the one override it knows
// of into a base method, behind a test of the vtable slot.
#define ZW_EXPORT extern "C" __attribute__((visibility("default"), noinline))

// Base::run calls get(), whose only definition is Derived's: the inlined
// copy reads Derived::d (0x10), which is no member of Base.
struct Base {
    virtual ~Base() {}
    virtual long get() = 0;
    virtual long run();
    long b = 1;
};
struct Derived : Base {
    long get() override { return d * 3; }
    long d = 2;
};
long Base::run() { return get() + b; }

// Own::run calls get(), whose one definition is Own's own: the inlined
// copy reads Own::o (0x10), a member of Own.
struct Own {
    virtual ~Own() {}
    virtual long get();
    virtual long run();
    long a = 3;
    long o = 4;
};
long Own::get() { return o * 5; }
long Own::run() { return get() + a; }

static Derived derived;
static Own own;
ZW_EXPORT long use(int i) {
    Base *p = &derived;
    Own *q = &own;
    if (i) asm("" : "+r"(p), "+r"(q));
    return p->run() + q->run();
}
