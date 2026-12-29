// Direct calls that pass on what the function received.
// Build with ./build.sh msvc.
#define EXPORT extern "C" __declspec(dllexport) __declspec(noinline)
#define NOINLINE __declspec(noinline)

struct Thing;
extern "C" __declspec(dllexport) void (*hook)(Thing *, int, int) = 0;
extern "C" __declspec(dllexport) int calls = 0;
extern "C" int _fltused = 0;

struct Thing {
    int a;
    Thing *next;
    NOINLINE void told(int by) { hook(this, by, 3); }
    NOINLINE void one() { calls++; }
    NOINLINE void add(int by) { a += by; }
    NOINLINE void last(int by, int to) { a += to; calls++; }
    NOINLINE void scale(double by) { a = (int)(a * by); }
    NOINLINE void flag(bool by) { a += by; }
    NOINLINE void wide(long long by) { a += (int)(by >> 3); }
    NOINLINE void low(char by) { a += by; }
    NOINLINE void fifth(int b, int c, int d, int e) { a += b * c + d * e; }
};
NOINLINE void count(int by) { calls++; }

// `add` and `scale` read what they are given.
EXPORT int add_on(Thing *t, int by) { t->add(by); return ++calls; }
EXPORT int add_past(Thing *t, int by) { if (by > 3) calls += 2; t->add(by); return ++calls; }
EXPORT int add_either(Thing *t, int by) { if (t->a > 3) by = 7; t->add(by); return ++calls; }
EXPORT int add_kept(Thing *t, int by) { hook(0, 1, 2); t->add(by); return ++calls; }
EXPORT int add_all(Thing *t, int by) { do t->add(by); while (++calls & 7); return calls; }
EXPORT int scale_on(Thing *t, double by) { t->scale(by); return ++calls; }
// `told` hands its registers to code that is not known.
EXPORT int tell(Thing *t, int by) { t->told(by); return ++calls; }
EXPORT int tell_next(Thing *t, int by) { t->next->told(by); return ++calls; }
EXPORT int tell_less(Thing *t, int by) { t->told(by - 1); return ++calls; }
// `one` reads no register, `last` not the second.
EXPORT int count_one(Thing *t) { t->one(); return ++calls; }
EXPORT int last_on(Thing *t, int by, int to) { t->last(by, to); return ++calls; }
// Another value in the register, or none that is known.
EXPORT int after_call(Thing *t) { hook(t, 1, 2); t->one(); return ++calls; }
EXPORT int count_next(Thing *t) { t->next->one(); return ++calls; }
EXPORT int count_address(Thing *t) { count((int)(__int64)t); return ++calls; }
// Less than the parameter is known of the register, or it is on the stack.
EXPORT int add_low(Thing *t, char by) { t->add(by); return ++calls; }
EXPORT int low_on(Thing *t, int by) { t->low((char)by); return ++calls; }
EXPORT int fifth_on(Thing *t, int b, int c, int d, int e) { t->fifth(b, c, d, e); return ++calls; }
EXPORT int flag_on(Thing *t, int by) { t->flag((bool &)by); return ++calls; }
EXPORT int flag_same(Thing *t, bool by) { t->flag(by); return ++calls; }
EXPORT int wide_on(Thing *t, unsigned by) { t->wide(by); return ++calls; }
// `mixed` reads none of the four, so nothing says that `x`, in the register it
// came in, is the second.
extern "C" __declspec(dllexport) int table[64] = {0};
NOINLINE int mixed(Thing *t, float x, int k, float y) {
    for (int i = 1; i < 64; i++)
        if (table[i] > table[i - 1]) table[i - 1] = ++calls;
    return calls;
}
EXPORT int mixed_on(Thing *t, float x, int q, float y) { return mixed(t, x, 5, y) + 1; }
