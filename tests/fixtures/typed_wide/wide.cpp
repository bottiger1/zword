// Neighbouring members the compilers give their constants with one store,
// and flags they test in one byte. Synthetic.
#ifdef _MSC_VER
#define API extern "C" __declspec(dllexport)
extern "C" int _fltused = 0;
extern "C" void *memset(void *, int, unsigned long long);
#pragma intrinsic(memset)
#else
#define API extern "C" __attribute__((visibility("default")))
#define memset __builtin_memset
#endif

struct job {
    int id;
    int count;
    float scale;
    float shift;
    job *next;
    job *prev;
    unsigned flags;
    bool on;
    bool dirty;
    short kind;
    int first;
    int last;
    int slots[2];
};

// The byte behind `tag` is nobody's.
struct gap {
    int size;
    short tag;
};

struct bits {
    int size;
    unsigned low : 3;
    unsigned high : 29;
};

struct either {
    int size;
    union {
        int number;
        float real;
    };
};

struct table {
    long long key;
    int from;
    int to;
    job *job_of;
};

table tables[4];
int passed;

API void clear_pair(job *j) {
    j->first = 0;
    j->last = 0;
}

API void clear_floats(job *j) {
    j->scale = 0.0f;
    j->shift = 0.0f;
}

API void clear_links(job *j) {
    j->next = 0;
    j->prev = 0;
    passed = j->id;
}

API void both_unset(job *j) {
    j->first = -1;
    j->last = -1;
}

API void numbered(job *j) {
    j->first = 7;
    j->last = 9;
}

API void one_scale(job *j) {
    j->scale = 1.0f;
    j->shift = 0.0f;
}

API void small_ones(job *j) {
    j->on = true;
    j->dirty = false;
    j->kind = -1;
}

API void clear_gap(gap *g) {
    memset(g, 0, sizeof *g);
}

API void clear_bits(bits *b) {
    b->size = 0;
    b->low = 0;
    b->high = 0;
}

API void clear_either(either *e) {
    e->size = 0;
    e->number = 0;
}

API void clear_table() {
    tables[2].from = 0;
    tables[2].to = 0;
}

API int flagged(job *j) {
    if (j->flags & 0x4000)
        return j->id;
    return passed;
}

API int unflagged(job *j) {
    if (!(j->flags & 0x300000))
        passed++;
    return passed;
}

enum mode { MODE_OFF, MODE_FAST = 3, MODE_ANY = -1 };

struct timer {
    void *owner;
    float started;
    float length;
    mode now;
    mode after;
    int count;
    bool on;
    bool done;
    const float fixed;
};

API void unset_times(timer *t) {
    t->started = -1.0f;
    t->length = -1.0f;
}

API void set_modes(timer *t) {
    t->now = MODE_FAST;
    t->after = MODE_ANY;
}

API void same_modes(timer *t) {
    t->now = MODE_FAST;
    t->after = MODE_FAST;
}

// 0x3f800000 is 1.0f and a number.
API void one_and_number(timer *t) {
    t->length = 1.0f;
    t->count = 0x3f800000;
}

API void no_mode(timer *t) {
    t->now = MODE_OFF;
    t->count = 0;
}

API void both_flags(timer *t) {
    t->on = true;
    t->done = true;
}

API void odd_mode(timer *t) {
    t->now = (mode)17;
    t->count = 17;
}

// The constant's name is another thing's here.
API void named_alike(timer *MODE_FAST) {
    MODE_FAST->now = (mode)3;
    MODE_FAST->after = (mode)3;
    passed = MODE_FAST->count;
}

// No assignment to `fixed` compiles.
API void fixed_too(timer *t) {
    t->length = 1.0f;
    const_cast<float &>(t->fixed) = 1.0f;
}
