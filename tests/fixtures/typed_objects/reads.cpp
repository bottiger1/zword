// What is read before a call and used behind it, where the call is hard to
// see in the text, and strings that spell what the text is made of.
// Built like mirrors.cpp (build.sh), with /O1, and by g++ with -O1.
#ifdef _MSC_VER
#define ALONE __declspec(noinline)
#define API extern "C" __declspec(dllexport)
extern "C" void _ReadWriteBarrier(void);
#pragma intrinsic(_ReadWriteBarrier)
#define SETTLED() _ReadWriteBarrier()
extern "C" int _fltused = 1;
#else
#define ALONE __attribute__((noipa))
#define API extern "C" __attribute__((visibility("default")))
#define SETTLED() __asm__ volatile("" ::: "memory")
#endif

int total = 10;
volatile int spins;

ALONE int say(const char *text) {
    SETTLED();
    total = total * 3 + text[0];
    return total + 1;
}

// The strings name a variable of the text and open a bracket.
API int named(volatile int *from) {
    *from;
    return say("v1");
}
API int escaped(volatile int *from) {
    *from;
    return say("\"v1\" // v1 (");
}
API int bracket(int *from) {
    int before = *from;
    SETTLED();
    if (say("size (") == before) return 7;
    return 3;
}

// The callee's name ends in its template's arguments.
template <class T> ALONE unsigned bump(void *at, T by) {
    SETTLED();
    *(unsigned *)at += (unsigned)by;
    return total += by;
}
template <class T> ALONE float scale(float *at, T by) {
    SETTLED();
    return *at *= (float)by;
}
API unsigned behind_bump(void *at, int by) {
    unsigned before = *(unsigned *)at;
    unsigned after = bump<int>(at, by);
    return after % 7 + before;
}
API float behind_scale(float *at, int by) {
    float before = *at;
    float after = scale<int>(at, by);
    return after - before;
}

// In the image alone each member function is called by the slot of a table.
struct Shelf {
    long long rows;
    int count;
    int used;
    virtual int size(int more);
    virtual int room(int wanted);
    virtual int both(int more);
};
int Shelf::size(int more) {
    SETTLED();
    used += more * 7;
    rows += 3;
    return count += more;
}
int Shelf::room(int wanted) {
    int before = used;
    int now = size(1);
    return now - before >= wanted;
}
int Shelf::both(int more) {
    int before = used;
    return size(more) * 3 + before;
}
Shelf shelf;
API int use(Shelf *of, int wanted) { return of->room(wanted) + of->both(wanted); }

// The callee's name ends in an operator.
struct Tally {
    unsigned count;
    unsigned added;
    unsigned operator+(int more);
    unsigned operator[](int more);
    unsigned operator()(int more);
};
ALONE unsigned Tally::operator+(int more) { SETTLED(); added += count; return count += more; }
ALONE unsigned Tally::operator[](int more) { SETTLED(); added -= count; return count += more; }
ALONE unsigned Tally::operator()(int more) { SETTLED(); added *= count; return count += more; }
API unsigned plus(Tally *of, int more) {
    unsigned before = of->count;
    unsigned now = *of + more;
    return now * 3 - before;
}
API unsigned at(Tally *of, int more) {
    unsigned before = of->count;
    unsigned now = (*of)[more];
    return now * 3 - before;
}
API unsigned call(Tally *of, int more) {
    unsigned before = of->count;
    unsigned now = (*of)(more);
    return now * 3 - before;
}

// Twice an integer of 16 bits is no floating-point number.
struct Halves { int first; unsigned short second; };
API unsigned doubled(Halves *of) { return (unsigned short)(of->second * 2); }
