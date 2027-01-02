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

// --- an object without a name in the place of a variable no longer, or not
// yet, in use

struct Cart {
    unsigned long long plate;
    int wheels;
    unsigned seats;
};
struct Hire;
NI void hire(Hire *h, int key);
NI void leave(Hire *h);
struct Hire {
    int day;
    int days;
    Cart *cart;
    int rest[10];
    Hire(int key) { hire(this, key); }
    ~Hire() { leave(this); }
    Cart *get() const { return cart; }
};
Cart carts[4];

NI void hire(Hire *h, int key) {
    tally += key;
    h->day = key;
    h->days = 2;
    h->cart = &carts[key & 3];
    h->rest[2] = key;
}
NI void leave(Hire *h) { tally += h->day; }
NI void beep(int by) { tally += by; }
NI void note(const void *h) { tally += *(const int *)h; }
NI void *any(int key) { tally += 1; return &carts[key & 3]; }

// Filled by stores and given to nothing that says what it is.
struct Lend {
    int day;
    int days;
    Cart *cart;
    int rest[10];
    Lend(int key) {
        cart = (Cart *)any(key);
        day = key;
        days = 1;
        for (int &each : rest) each = key;
        note(this);
    }
    ~Lend() { note(this); }
    Cart *get() const { return cart; }
};

NI void weigh_then_hire(int n) {
    for (int i = 0; i < n; i++) {
        Search s;
        find(i, &s);
        Parcel *p = s.parcel;
        beep(1);
        p->weight = i;
        Cart *c = Hire(i).get();
        beep(2);
        c->wheels = 4;
        c->seats = n;
    }
}
NI void weigh_then_lend(int n) {
    for (int i = 0; i < n; i++) {
        Search s;
        find(i, &s);
        Parcel *p = s.parcel;
        beep(1);
        p->weight = i;
        Cart *c = Lend(i).get();
        beep(2);
        c->wheels = 4;
        c->seats = n;
    }
}
NI int weigh_after_hire(int n) {
    Cart *c = Hire(n).get();
    beep(2);
    int sum = c->wheels + c->seats;
    Search s;
    find(n, &s);
    Parcel *p = s.parcel;
    beep(1);
    return sum + p->weight + p->marks;
}
NI int weigh_after_lend(int n) {
    Cart *c = Lend(n).get();
    beep(2);
    int sum = c->wheels + c->seats;
    Search s;
    find(n, &s);
    Parcel *p = s.parcel;
    beep(1);
    return sum + p->weight + p->marks;
}

// On one way the variable is filled, on the other only the object before it.
NI int weigh_either_way(int n) {
    int sum = 0;
    for (int i = 0; i < n; i++) {
        Search s;
        if (i & 1) find(i, &s);
        else note(&s);
        Parcel *p = s.parcel;
        beep(1);
        sum += p->weight + p->marks;
    }
    return sum;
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

extern "C" {
int _fltused;
}
