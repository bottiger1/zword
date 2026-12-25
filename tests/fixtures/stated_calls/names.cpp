// Functions a user names that do not return, variables a user types that the
// code uses in another way too, and calls that end a function with a jump.
#ifdef _MSC_VER
#define API extern "C" __declspec(dllexport)
#define APART __declspec(noinline)
#define NEVER __declspec(noreturn)
// The runtime's class, for the type information of the classes below.
class type_info {
public:
    virtual ~type_info();
    void *data;
};
type_info::~type_info() {}
void operator delete(void *, unsigned long long) {}
extern "C" int _fltused = 0;
#else
#define API extern "C" __attribute__((visibility("default")))
#define APART __attribute__((noipa))
#define NEVER __attribute__((noreturn))
#endif

API int noted;
int noted;
APART static void note(int n) { noted += n; }

#ifdef _MSC_VER
extern "C" void __fastfail(unsigned int);
#pragma intrinsic(__fastfail)
#pragma warning(disable : 4645 4646 4715 4716)
__declspec(noreturn) APART static void stop() {
    for (;;)
        __fastfail(7);
}
extern "C" int __cdecl _purecall(void) {
    note(25);
    stop();
}
#else
NEVER APART static void stop() { __builtin_trap(); }
extern "C" __attribute__((visibility("hidden"), noreturn)) void __cxa_pure_virtual(void) {
    note(25);
    stop();
}
#endif

// Two classes without a common base, each with a pure function.
struct Door {
    int k;
    APART Door(int n);
    virtual int open(int n) = 0;
};
struct Lamp {
    int k;
    APART Lamp(int n);
    virtual int light(int n) = 0;
};
API void *last;
void *last;
APART Door::Door(int n) : k(n) { last = this; }
APART Lamp::Lamp(int n) : k(n) { last = this; }
struct Gate : Door {
    APART Gate(int n) : Door(n) {}
    int open(int n) override { return k * 3 + n; }
};
struct Bulb : Lamp {
    APART Bulb(int n) : Lamp(n) {}
    int light(int n) override { return k * 5 - n; }
};
// A function of the class that ends the program.
struct Job {
    int k;
    APART Job(int n);
    virtual int run(int n);
    virtual int fatal(int n);
};
APART Job::Job(int n) : k(n) { last = this; }
int Job::run(int n) { return n + k; }
int Job::fatal(int n) {
    note(k + n);
    stop();
}
struct Task : Job {
    APART Task(int n) : Job(n) {}
    int run(int n) override { return n - k; }
};
API int make(int n) {
    Gate gate(n);
    Bulb bulb(n);
    Job job(n);
    Task task(n);
    return ((Job *)last)->k + noted;
}
API int enter(Door *d, int n) { return d->open(n) * 3; }
API int fail(Job *j, int n) { return j->fatal(n) * 3; }

// Eight bytes and two times four.
struct Cell {
    long long whole;
    int low;
    int high;
};
API Cell *cells[4];
Cell *cells[4];
API long long fill(int at, int n) {
    Cell *cell = cells[at];
    cell->low = n;
    cell->whole = (long long)noted + 16;
    cell->high = n * 2;
    note(n);
    cell->low += noted;
    return cell->whole + cell->high;
}

// Calls that end a function: `halt` does not come back, and whoever jumps to
// it returns nothing of its.
struct Unit {
    NEVER virtual int halt(int n);
    virtual int get(int n);
    virtual float level(int n);
    int id;
    float f;
    char *text;
};
API float number_or_halt(Unit *u, int n) {
    if (u->get(1) > 3)
        return u->f;
    u->halt(n);
}
API char *text_or_halt(Unit *u, int n) {
    if (u->get(1) > 3)
        return u->text;
    u->halt(n);
}
API int hand_on(Unit *u, int n) { return u->get(n); }
// The callee came back: this function goes on, and returns what it got.
API float level_kept(Unit *u, int n) {
    float level = u->level(n);
    u->id = 1;
    return level;
}
