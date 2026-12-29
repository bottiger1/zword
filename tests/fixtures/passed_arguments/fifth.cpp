// Calls through a pointer that take more arguments than there are registers,
// and calls that take fewer beside a local variable in the same place.
// Build with ./build.sh msvc.
#define EXPORT extern "C" __declspec(dllexport) __declspec(noinline)
typedef __int64 word;

struct Sink {
    virtual bool four(word a, word b, word c, word d) = 0;
    virtual void flag(word a, word b, word c, bool d) = 0;
    virtual void area(float a, float b, float c, float d) = 0;
    virtual void six(word a, word b, word c, word *d, int e) = 0;
    virtual void one(word a) = 0;
    virtual void none() = 0;
    virtual void at(word *place) = 0;
};
struct Pair { word first; word second[3]; };
struct Holder { word tag; Sink *sink; };

extern "C" int _fltused = 0;
extern "C" __declspec(dllexport) word *kept = 0;

// Every argument received is handed on, the last one from slot to slot.
EXPORT bool hand_all(Holder *h, word a, word b, word c, word d) {
    Sink *s = h->sink;
    return s && s->four(a, b, c, d) != false;
}
EXPORT bool hand_const(Holder *h, word a, word b, word c) {
    return h->sink->four(a, b, c, 77) == false;
}
EXPORT int hand_flag(Sink *s, word a, word b) {
    s->flag(a, b, 5, true);
    return 3;
}
EXPORT int hand_more(Sink *s, word a, word b, word c) {
    word place[2] = {a, b};
    s->six(a, b, c, place, 9);
    return (int)place[1];
}
// The last register argument and the one after it are numbers.
EXPORT int hand_area(Sink *s, float w) {
    s->none();
    s->area(0.0f, 1.0f, w, w);
    return 1;
}
EXPORT int by_pointer(int (*f)(word, word, word, word, word), word a, word b, word c, word e) {
    return f(a, b, c, 0, e) + 1;
}
// A jump: the fifth argument goes into the slot this function received.
EXPORT void jump_on(Holder *h, word a, word b, word c, word d) {
    h->sink->flag(a, b, c, d != 0);
}
// No fifth argument: what lies in the first slot is a local variable.
EXPORT word local_inner(Sink *s, word a) {
    Pair p;
    p.first = a;
    p.second[0] = a + 1;
    s->at(p.second);
    return p.second[0];
}
EXPORT word local_kept(Sink *s, word a) {
    Pair p;
    kept = p.second;
    p.first = a;
    s->none();
    return p.second[1];
}
EXPORT word local_read(Sink *s, word a) {
    volatile word v = a;
    s->none();
    return v;
}
EXPORT int local_volatile(Sink *s, word a) {
    volatile word v = a;
    s->none();
    return 2;
}
EXPORT int local_after(Sink *s, word a) {
    s->none();
    volatile int v = 4;
    s->one(a);
    return 6;
}
EXPORT int three_only(Sink *s, word a) {
    s->one(a);
    s->one(a + 1);
    return 1;
}
// One parameter. The registers after it are written for the last call alone.
EXPORT word own_header(Sink *s) {
    Pair p;
    if (kept > (word *)3) {
        kept = p.second;
        p.first = (word)kept;
        s->none();
    }
    word w = (word)kept;
    return ((word(*)(Sink *, bool, bool, bool))w)(s, w != 0, w != 1, w != 2);
}

// Five arguments. R8 holds `e`, which the function reads before it passes it:
// only the prototype says that the call takes that register.
struct Table {
    word (*five)(word, word, word, word, word);
    word (*six)(word, word, word, word, word, word);
};
extern "C" __declspec(dllexport) Table table = {};
EXPORT word all_noted(word a, word b, word c, word d, word e) {
    return 1 + table.five(1, 2, e, d, e > 4 ? e : 7);
}
EXPORT word all_noted_six(Table *t, word b, word c, word d, word e) {
    return 1 + t->six(1, 2, e, d, e > 4 ? e : 7, 8);
}
EXPORT bool all_noted_slot(Sink *s, word b, word c, word d, word e) {
    return s->four(1, e, d, e > 4 ? e : 7) == false;
}
