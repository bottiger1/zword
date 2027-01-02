// Pointers in the members of the function's own variables, which the debug
// information places in the frame, and results in functions returning nothing.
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
struct Search {
    float part;
    int count;
    Parcel *parcel;
    Van *van;
    void *any;
    unsigned long long stamp;
    union {
        Parcel *held;
        Van *towed;
    };
};

volatile unsigned long long tally;
Parcel *shelves[8];
Van vans[4];

NI void find(int key, Search *out) {
    tally += key;
    out->count = key;
    out->parcel = shelves[key & 7];
    out->van = &vans[key & 3];
    out->any = out->parcel;
    out->held = out->parcel;
    out->stamp = key;
}
NI void fix(Parcel *p) { tally += p->weight; }
NI Parcel *inside(Parcel *p) { tally += 1; return p->inner; }
NI unsigned long long count_up(unsigned long long by) { tally += by; return tally * 3; }

// --- a pointer read from a variable in the frame

NI int weigh_found(int key) {
    Search s;
    find(key, &s);
    Parcel *p = s.parcel;
    fix(p);
    if (p->marks & 8) fix(p);
    return p->weight + p->marks;
}
NI int weigh_all(int key) {
    Search s;
    find(key, &s);
    int sum = 0;
    for (Parcel *p = s.parcel; p; p = p->next) {
        sum += p->weight;
        fix(p);
    }
    return sum + s.count;
}
NI unsigned long long read_plate(int key) {
    Search s;
    find(key, &s);
    Van *v = s.van;
    find(key + 1, &s);
    return v->plate + v->seats;
}

// A pointer that is only kept in a variable in the frame, as one of another
// type.
static inline void keep(Search *s, Parcel *p, int key) {
    find(key, s);
    s->van = (Van *)p;
}
NI int weigh_kept(Parcel **from, int key) {
    Search s;
    keep(&s, *from, key);
    find(key + 1, &s);
    return s.count;
}

// A member of a union, and a number.
NI int weigh_either(int key) {
    Search s;
    find(key, &s);
    Parcel *p = s.held;
    find(key + 1, &s);
    return p->weight + p->marks;
}
NI unsigned long long stamp_of(int key) {
    Search s;
    find(key, &s);
    unsigned long long at = s.stamp;
    find(key + 1, &s);
    return *(unsigned *)(at + 12) + at;
}

// --- values in one register of a function that returns nothing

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

extern "C" {
int _fltused;
}
