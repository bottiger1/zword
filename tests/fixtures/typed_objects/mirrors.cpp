// Members a compiler keeps in a register over stores that do not reach them.
// `clear_names` reads members alone; every other function has a variable of
// its own whose value the member no longer has where it is used. Nothing here
// is ever run.
#ifdef _MSC_VER
#define EXPORT extern "C" __declspec(dllexport)
#define NOINLINE __declspec(noinline)
#else
#define EXPORT extern "C" __attribute__((visibility("default")))
#define NOINLINE __attribute__((noinline))
#endif

struct Memory {
    char **data;
    int allocated;
    int grow;
};
struct List {
    Memory memory;
    int size;
    char **elements;
};
struct Gauge {
    int level;
    int other;
    volatile int live;
    union {
        int whole;
        short half;
    };
    unsigned mask;
    Gauge *next;
};

List names;
Gauge gauge;
volatile int sink;

NOINLINE void release(void *data) { names.memory.grow = sink + (data != 0); }
NOINLINE void tick() {
    gauge.level = sink;
    gauge.whole = sink;
    gauge.mask = sink;
}
NOINLINE void show(int value) { sink = value; }

static inline void purge(Memory &memory) {
    if (memory.grow >= 0) {
        if (memory.data) {
            release(memory.data);
            memory.data = 0;
        }
        memory.allocated = 0;
    }
}
EXPORT void clear_names() {
    names.size = 0;
    purge(names.memory);
    names.elements = names.memory.data;
    purge(names.memory);
}
// Nothing changes it before the return: the shape of the ones below.
EXPORT int kept(int most) {
    int level = gauge.level;
    if (level > most) {
        tick();
        level = gauge.level;
    }
    gauge.other = 1;
    return level > 7;
}
// A call may change it.
EXPORT int over_call(int most) {
    int level = gauge.level;
    if (level > most) {
        tick();
        level = gauge.level;
    }
    tick();
    return level > 7;
}
// So may a store through a pointer.
EXPORT int over_store(int most, int *to) {
    int level = gauge.level;
    if (level > most) {
        tick();
        level = gauge.level;
    }
    to[0] = 5;
    to[1] = most;
    to[2] = 6;
    to[3] = 7;
    return level > 7;
}
// The other member of a union is in the same bytes.
EXPORT int over_sibling(int most) {
    int whole = gauge.whole;
    if (whole > most) {
        tick();
        whole = gauge.whole;
    }
    gauge.half = 7;
    return whole > 7;
}
// Two reads of a `volatile` member need not agree.
EXPORT int read_live(int most) {
    int live = gauge.live;
    if (live > most) {
        tick();
        live = gauge.live;
    }
    gauge.other = 1;
    return live > 7;
}
// The pointer goes on to another object.
EXPORT int step_on(Gauge *of, int most) {
    int level = of->level;
    if (level > most) {
        tick();
        level = of->level;
    }
    of = of->next;
    of->other = 1;
    return level > of->level;
}
// The variable alone gets the constant.
EXPORT int cleared_alone(int most) {
    int level = gauge.level;
    if (level > most) {
        tick();
        level = gauge.level;
        if (level == most) level = 0;
    }
    gauge.other = 1;
    return level > 7;
}
