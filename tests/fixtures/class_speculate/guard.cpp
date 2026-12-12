// Speculative devirtualization guards in other spellings.
#define ZW_EXPORT extern "C" __attribute__((visibility("default"), noinline))

// Base::run calls get(), whose only definition is Derived's: g++ inlines it
// behind a test of the slot. Built with default visibility, the address of
// Derived::get is loaded from the GOT.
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

// Own::run inlines its own get(): Own::o (0x10) is Own's.
struct Own {
    virtual ~Own() {}
    virtual long get();
    virtual long run();
    long a = 3;
    long o = 4;
};
long Own::get() { return o * 5; }
long Own::run() { return get() + a; }

// Two guards, one inside the other, naming two overrides of a derived
// class through asm labels: Outer::run reads Inner's 0x10 under the first
// and 0x18 under both, and its own 0x8 after them.
struct Outer {
    virtual ~Outer() {}
    virtual long f() { return x; }
    virtual long g() { return x; }
    virtual long run();
    long x = 1;
};
struct Inner : Outer {
    long f() override { return y[0]; }
    long g() override { return y[1]; }
    long y[2] = {};
};
extern "C" long inner_f(Inner *) asm("_ZN5Inner1fEv");
extern "C" long inner_g(Inner *) asm("_ZN5Inner1gEv");
long Outer::run() {
    void **table = *(void ***)this;
    long r = 0;
    if (table[2] == (void *)&inner_f) {
        r += ((long *)this)[2];
        if (table[3] == (void *)&inner_g) r += ((long *)this)[3];
        else r += g();
    } else {
        r += f();
    }
    return r + x;
}

static Derived derived;
static Own own;
static Inner inner;
static Outer outer;
ZW_EXPORT long use(int i) {
    Base *p = &derived;
    Own *q = &own;
    Outer *r = &inner, *s = &outer;
    if (i) asm("" : "+r"(p), "+r"(q), "+r"(r), "+r"(s));
    return p->run() + q->run() + r->run() + s->run() + r->f() + r->g();
}
