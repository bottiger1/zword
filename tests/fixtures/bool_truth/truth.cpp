// Members, globals, parameters and results that are `bool`, beside ones that
// only look like one: `int`, `unsigned char`, `BOOL`.
#ifdef _MSC_VER
#define NI __declspec(noinline)
#define EX extern "C" __declspec(dllexport)
#else
#define NI __attribute__((noinline))
#define EX extern "C" __attribute__((visibility("default")))
#endif
typedef int BOOL;
inline void *operator new(decltype(sizeof 0), void *at) { return at; }

struct lamp {
    virtual bool lit(int row);
    virtual int level(int row);
    virtual unsigned char shade(int row);
    int watts;
    bool on;
    bool hot;
    unsigned char mode;
    BOOL wide;
    volatile bool alarm;
    bool slow : 1;
    bool loud : 1;
};

int g_count;
bool g_ready;

NI bool lamp::lit(int row) { return watts > row; }
NI int lamp::level(int row) { return watts & row; }
NI unsigned char lamp::shade(int row) { return (unsigned char)(watts + row); }

NI bool warm(const lamp *l, int row) { return l->watts > row * 3; }
NI BOOL wide(const lamp *l, int row) { return l->wide & row; }
NI unsigned char shade(const lamp *l, int row) { return (unsigned char)(l->mode + row); }
NI void note(int number) { g_count = g_count * 5 + number; }
NI void take(bool state, int number) { g_count = state ? number : g_count ^ number; }

// Its table.
EX void made(lamp *l) { new (l) lamp; }

EX void members(lamp *l, int n) {
    if (l->on) note(1);
    if (!l->hot) note(2);
    if (l->mode) note(3);
    if (!l->wide) note(4);
    if (l->alarm) note(5);
    if (l->loud) note(6);
    if (g_ready) note(n);
}

EX void results(lamp *l, int n) {
    if (warm(l, n)) note(1);
    if (!warm(l, 2)) note(2);
    if (wide(l, n)) note(3);
    if (!shade(l, n)) note(4);
}

EX void virtuals(lamp *l, int n) {
    if (l->lit(n)) note(1);
    if (!l->lit(3)) note(2);
    if (l->level(n)) note(3);
    if (!l->shade(n)) note(4);
}

EX bool returned(lamp *l, int n) {
    if (n == 3) return !warm(l, n);
    return !l->on;
}

EX int number(lamp *l, int n) {
    return warm(l, n) + l->mode * 2;
}

EX void parameters(lamp *l, bool state, bool, int n) {
    if (state) note(n);
    l->hot = !state;
    take(l->on, n);
}

EX void kept(lamp *l, int n) {
    bool first = warm(l, n);
    note(n);
    if (first) note(7);
    take(first, 8);
}

EX int compared(lamp *l, const lamp *m) {
    return l->on == m->on ? 1 : 2;
}
