// A slot test against a writable function pointer, not a GOT slot: the
// pointer starts as the address of Hooker::get, bound by a relocation in
// .data, but the program may change it, so the test says nothing of the
// object's class. Hooked::run's read of 0x20 (Hooked::w[2]) stays.
#define ZW_EXPORT extern "C" __attribute__((visibility("default"), noinline))

struct Hooked {
    virtual ~Hooked() {}
    virtual long get() { return h; }
    virtual long run();
    long h = 1;
    long w[4] = {};
};
struct Hooker : Hooked {
    long get() override;
};
long Hooker::get() { return w[3]; }
extern "C" long hooker_get(Hooker *) asm("_ZN6Hooker3getEv");
__attribute__((visibility("hidden"))) void *volatile hook = (void *)&hooker_get;
ZW_EXPORT void set_hook(void *p) { hook = p; }
long Hooked::run() {
    void **table = *(void ***)this;
    if (table[2] == hook) return ((long *)this)[4] + h;
    return get() + h;
}

static Hooked hooked;
static Hooker hooker;
ZW_EXPORT long use(int i) {
    Hooked *p = &hooked, *q = &hooker;
    if (i) asm("" : "+r"(p), "+r"(q));
    return p->run() + q->run();
}
