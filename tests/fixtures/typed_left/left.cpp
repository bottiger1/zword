// Results and pointers that functions returning nothing leave in the register of
// the result.
#ifdef _MSC_VER
#define NI extern "C" __declspec(dllexport) __declspec(noinline)
#else
#define NI extern "C" __attribute__((visibility("default"), noinline))
#endif

struct Parcel {
    Parcel *next;
    int weight;
    unsigned marks;
    float size[3];
    const char *label;
    Parcel *inner;
};
struct Van {
    int wheels;
    int seats;
    unsigned long long plate;
};
volatile unsigned long long tally;
Parcel *shelves[8];
Van vans[4];

NI void fix(Parcel *p) { tally += p->weight; }
NI Parcel *inside(Parcel *p) { tally += 1; return p->inner; }
NI unsigned long long count_up(unsigned long long by) { tally += by; return tally * 3; }

struct Clock {
    int step;
    float now;
};
struct Meter {
    unsigned long long id;
    float *marks;
    int count;
    float sum;
    float high;
};
Clock *wall_clock;

NI int renew(Meter *m) { tally += m->count; return m->count + 1; }
NI Parcel *first(int key) { tally += key; return shelves[key & 7]; }

NI void decay(Meter *m) {
    renew(m);
    m->sum = 0;
    for (int i = 0; i < m->count; i++) {
        float *mark = m->marks + i * 2;
        if (!(wall_clock->now - mark[0] > 5.0f)) m->sum += mark[1];
    }
    m->sum *= 0.2f;
    if (m->sum > m->high) m->high = m->sum;
}
NI void weigh_first(Meter *m, int n) {
    Parcel *p = first(n);
    if (p) {
        p->weight = n;
        for (int i = 0; i < n; i++) {
            m->sum += wall_clock->now;
            if (m->sum > 9) m->count = renew(m);
        }
    }
}

// What the last call leaves is the third value.
NI Van *parked(int key) { tally += 2; return &vans[key & 3]; }
NI void restock(int n, unsigned *out) {
    if (parked(n)->seats > n) return;
    Parcel *p = first(n);
    if (!p) return;
    fix(p);
    fix(p);
    unsigned marks = p->marks;
    if (*out == marks) return;
    count_up(n);
    *out = marks;
}

// The same, but the last value is returned, and one where a later line reads
// either.
NI unsigned long long weigh_and_tell(Meter *m, int n) {
    unsigned long long told = (unsigned long long)first(n);
    if (told) {
        ((Parcel *)told)->weight = n;
        for (int i = 0; i < n; i++) {
            told = (unsigned long long)wall_clock;
            m->sum += wall_clock->now;
            if (m->sum > 9) told = m->count = renew(m);
        }
    }
    return told;
}
NI void mark_or_count(Parcel *p, int n) {
    unsigned long long told = (unsigned long long)inside(p);
    if (n > 3) told = count_up(n);
    tally = told >> 3;
}

// Three pointers and a number in one register: a variable for each has no line
// to be declared in.
struct Item {
    Item *next;
    int kind;
    unsigned marks;
    float at[3];
    unsigned long long serial;
};
struct Crate : Item {
    int more;
};
struct Depot {
    int n;
    int m;
    Item *item;
    Van *van;
    Crate *crate;
    union {
        Item *first;
        unsigned long long key;
    };
};
#ifdef _MSC_VER
#pragma optimize("s", on)
#endif
NI void hand_on(Depot *d, int n) {
    Item *item = d->item;
    if (item->kind) {
        Van *van = d->van;
        if (van->seats) {
            Crate *crate = d->crate;
            crate->more = crate->kind;
            d->key = crate->serial;
        }
    }
}

// A number in XMM0 is returned: what is left in RAX is none, but one is missing.
struct Scale {
    virtual float reading();
    virtual float most(int key);
    virtual double limit(int key);
    virtual Parcel *parcel(int key);
    virtual Van *van(int key);
    float last;
};
NI float weigh_on(Scale *s, int n) {
    float read = s->reading();
    if (read >= 0) return read;
    Parcel *p = s->parcel(n);
    if (!p) return read;
    p->weight = 1;
    Van *v = s->van(n);
    if (!v) return read;
    v->seats = 3;
    return s->most(n);
}
NI double limit_on(Scale *s, int n) {
    double read = s->limit(n);
    if (read >= 0) return read;
    Parcel *p = s->parcel(n);
    if (!p) return read;
    p->weight = 1;
    Van *v = s->van(n);
    if (!v) return read;
    v->seats = 3;
    return s->limit(n + 1);
}

extern "C" {
int _fltused;
}
