// Calls through a member that points to a member function, and calls through
// a table beside registers that hold what another way of the function needs.
struct Job;
struct Table {
    int (*ready)(Job *);
    int (*limit)(Job *, int);
    int (*make)(Job *, int);
    int (*grow)(Job *, Job *, int);
};
struct Job {
    const Table *table;
    int used, size, total;
    int (Job::*overflow)(int extra);
    Job *next;
    volatile int ticks;
    int grow(int extra);
};

struct Meter {
    virtual int read(unsigned long long at) = 0;
    virtual int count(int *into) = 0;
    virtual int scaled(int by) = 0;
};

#define API extern "C" __declspec(dllexport)

int Job::grow(int extra) { return size += extra; }

// One argument beside the object; `scale` and `most` are used up before.
API int need(Job *j, int extra, int scale, int most) {
    j->total = scale * j->size + most;
    return (j->*j->overflow)(extra + j->used) + 1;
}

API void prepare(Job *j) { j->overflow = &Job::grow; }

// What the clock said is wanted only where the table is not called; a
// volatile read stays where the source has it.
API int left(Job *j) {
    int now = j->ticks;
    if (j->size) {
        j->next->used = now;
        j->next->size = now * j->used;
        return 7;
    }
    return j->table->ready(j) + 1;
}

API int since(Job *j, int mode) {
    int before = j->ticks, now = j->ticks;
    if (mode) {
        j->used = now - before;
        return before;
    }
    return j->table->ready(j) + 1;
}

// The difference is made for the call alone.
API int room(Job *j) {
    if (j->size > j->total)
        return 7;
    return j->table->limit(j, j->size - j->used) + 1;
}

// Both calls take what they are given: the test and the move of the size to
// its other place are no use of their own.
API int resize(Job *j, int count) {
    Job *next = j->next;
    int size = count * j->size + j->used;
    if (next)
        return j->table->grow(j, next, size) + 1;
    return j->table->make(j, size) + 2;
}

// The number is passed with its upper half zero, whatever its sign.
API int wide(Meter *m, Job *j, int least) {
    int now = j->used, most = j->size;
    if (most < least) {
        j->used = now / 3;
        return 7;
    }
    return m->read((unsigned)now) + 1;
}

// The address of a member, stored before it is passed.
int *volatile kept;
API int place(Meter *m, Job *j) {
    kept = &j->total;
    return m->count(&j->total) + 1;
}

// edx still holds `limit * 3`, which the function computed for itself and
// passes, and xmm1 the number it received and compares.
extern "C" int _fltused = 0;
#pragma optimize("s", on)
int sum;
API int scale(Meter *m, float from, int limit) {
    int by = limit * 3;
    if (by > 77)
        sum = by;
    return limit + m->scaled(by) + (from > 0.5f);
}
#pragma optimize("", on)

// The code of the functions that are not inlined ignores what it is given.
#define NI __declspec(noinline)
struct Dial {
    virtual float turn(float from, float to) = 0;
    virtual float move(double from, double to) = 0;
    float most;
    double far;
};
float last;
int (*rest)();
NI int all(Job *) { return rest() + 1; }

// The first number goes where rdx still holds what a caller may pass.
API float turned(Dial *d) { return d->turn(0, d->most) + 1.0f; }
API float turned_from(Dial *d, float *from) {
    last = from[0] * 3.0f;
    return d->turn(last, from[1]) + 1.0f;
}
API float moved(Dial *d) { return d->move(0, d->far) + 1.0f; }
// xmm0 still holds the number the first call returned and the function
// stored, and rcx what is read later.
API int told(Dial *d, Job *j) {
    last = d->turn(0, d->most);
    Job *next = j->next;
    return all(next) + next->used;
}
