// Classes whose methods access the same bytes at different offsets, and a
// method body two unrelated classes share. Freestanding: no C++ runtime is
// linked.
typedef decltype(sizeof(0)) zw_size;
static unsigned char zw_heap[1 << 12];
static zw_size zw_used;
void *operator new(zw_size n) {
    void *p = zw_heap + zw_used;
    zw_used += (n + 15) & ~(zw_size)15;
    return p;
}
void operator delete(void *) noexcept {}
void operator delete(void *, zw_size) noexcept {}
#define ZW_EXPORT __attribute__((visibility("default")))
#define ZW_NOINLINE __attribute__((noinline))

// reset stores both floats with one 8-byte store; left reads one alone.
struct Timer {
    virtual ~Timer() {}
    virtual void reset();
    virtual float left(float now) { return now - stamp; }
    float duration = 1.0f;
    float stamp = 2.0f;
};
void Timer::reset() { duration = 0.0f; stamp = 0.0f; }

// A 64-bit field next to a 32-bit one: two fields.
struct Tally {
    virtual ~Tally() {}
    virtual void add();
    virtual int more() { return extra + 1; }
    long long total = 0;
    int extra = 0;
};
void Tally::add() { total += 3; }

// take copies both ints with one 8-byte move; first and second read
// each alone: two fields.
struct Pair {
    virtual ~Pair() {}
    virtual void take(Pair *other);
    virtual int first() { return a + 1; }
    virtual int second() { return b * 3; }
    int a = 1;
    int b = 2;
};
void Pair::take(Pair *other) { a = other->a; b = other->b; }

// Left and Right override sum and twice with the same code, which the
// linker folds: the folded bodies are held by the tables of Left and
// Right only, whose shared base is Base.
struct Base {
    virtual int get();
    virtual int sum() { return 0; }
    virtual int twice() { return 0; }
    int a = 1;
    int b = 2;
};
int Base::get() { return b; }

struct Left : Base {
    int sum() override { return x + y; }
    int twice() override { return a * 2; }
    int x = 3;
    int y = 4;
};

struct Right : Base {
    int sum() override { return x + y; }
    int twice() override { return a * 2; }
    int x = 5;
    int y = 6;
};

ZW_NOINLINE int run(Base *base) { return base->get() + base->sum() + base->twice(); }
ZW_NOINLINE float spin(Timer *timer, float now) { timer->reset(); return timer->left(now); }
ZW_NOINLINE int count(Tally *tally) { tally->add(); return tally->more(); }
ZW_NOINLINE int swap(Pair *one, Pair *two) { one->take(two); return one->first() + one->second(); }

extern "C" ZW_EXPORT int entry(int k) {
    Pair *one = new Pair;
    return run(new Base) + run(new Left) + run(new Right) + (int)spin(new Timer, (float)k)
        + count(new Tally) + swap(one, new Pair);
}
