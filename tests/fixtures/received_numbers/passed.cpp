// Numbers a function received and passes on through a pointer without an
// instruction for them: they stay in the XMM register of their position.
#define API extern "C" __declspec(dllexport)
extern "C" int _fltused = 0;
struct Dial {
    virtual float turn(float from, float to) = 0;
    virtual double move(int way, double to) = 0;
    virtual int step(int way) = 0;
    virtual int pair(int one, int two) = 0;
    int used;
    int (*told)(Dial *, float, float);
};

// xmm1 is written, xmm2 is as received.
API float turned(Dial *d, int, float to) { return d->turn(0, to) + 1.0f; }
API float turned_by_one(Dial *d, int, float to) { return d->turn(1.0f, to) + 1.0f; }
// edx is written, xmm2 is as received.
API double moved(Dial *d, int, double to) { return d->move(3, to) + 1.0; }
// Both are as received.
API float both(Dial *d, float from, float to) { return d->turn(from, to) + 1.0f; }
API int told(Dial *d, int, float to) { return d->told(d, 2.0f, to) + 1; }
// Takes one argument: xmm2 is none, though the caller received a number.
API int stepped(Dial *d, int, float to) { return d->step(5) + (to > 0.5f); }
API int stepped_only(Dial *d, int, float) { return d->step(5) + 1; }
// Tail calls, by a jump.
API float turned_last(Dial *d, int, float to) { return d->turn(0, to); }
// xmm2 is as received on one of two ways.
API float turned_either(Dial *d, int way, float to) {
    if (way)
        to = 2.0f;
    return d->turn(0, to) + 1.0f;
}
API int paired(Dial *d, int, int two) { return d->pair(4, two) + 1; }

// The callee has parameters it does not read.
int counted;
#define NI __declspec(noinline)
int table[64];
NI extern "C" int ignores(Dial *, int, int, float) {
    for (int i = 1; i < 64; i++)
        if (table[i] > table[i - 1])
            table[i - 1] = ++counted;
    return counted;
}
NI extern "C" int ignores_way(Dial *, int) {
    for (int i = 1; i < 64; i++)
        if (table[i] < table[i - 1])
            table[i - 1] = ++counted;
    return counted;
}
API int computed(Dial *d, int way, float to) {
    return ignores(d, way * 3 + d->used, way ^ 5, to * 2.0f) + 1;
}
// xmm2 holds a number of other work and is no argument.
API int converted(Dial *d, int, float to) { return ignores_way(d, (int)(to * 3.0f)) + 1; }

// Reads neither number: what the callers pass shows only in their code.
NI extern "C" int ignores_both(Dial *d, float, float) {
    for (int i = 1; i < 64; i++)
        if (table[i] == table[i - 1])
            table[i - 1] = ++counted;
    return d->used;
}
// xmm2 is as received; nothing in the code of the call says so.
API int ignored_after(Dial *d, float, float to) { return ignores_both(d, 3.0f, to) + 1; }
API int ignored_loaded(Dial *d, float, float to) { return ignores_both(d, *(float *)&d->used, to) + 1; }
// Received in other registers than the callee takes them in.
API int ignored_swapped(Dial *d, float from, float to) { return ignores_both(d, to, from) + 1; }
API int ignored_moved(Dial *d, float from) { return ignores_both(d, 3.0f, from) + 1; }
API int ignored_last(Dial *d, float, float to) { return ignores_both(d, to, 1.0f); }
// Both are written.
API int ignored_constants(Dial *d) { return ignores_both(d, 3.0f, 4.0f) + 1; }

// Calls the first entry with one number: nothing is in xmm2.
API float fewer(Dial *d) {
    typedef float (*Short)(Dial *, float);
    return (*(Short **)d)[0](d, 0) + 3.0f;
}

// Two numbers handed on in the registers they came in, before others.
NI extern "C" int six(float, float, int k, float, int, float) {
    for (int i = 4; i < 64; i++)
        if (table[i] > table[i - 1])
            table[i - 1] = ++counted;
    return counted;
}
API int first_two_received(float x, float y, float, float w) { return six(x, y, 7, w, 1, 2.0f) + 1; }
