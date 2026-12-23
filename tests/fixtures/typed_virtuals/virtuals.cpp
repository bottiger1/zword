// Calls through the tables of virtual functions of several shapes of class.
#ifdef _MSC_VER
#define API extern "C" __declspec(dllexport)
#else
#define API extern "C" __attribute__((visibility("default")))
#endif

struct Spot {
    int x, y;
};

struct Shape {
    int id;
    Spot at;
    virtual int area(int unit);
    virtual void move(Spot *by, int steps);
    virtual Shape *next();
    virtual ~Shape();
    virtual int set(int to);
    virtual int set(const char *to);
};

// Overrides, one with a result type of its own, and adds one.
struct Square : Shape {
    int length;
    int area(int unit) override;
    Square *next() override;
    virtual int side(Spot *of);
};

// The table pointer is no member of the first base.
struct Tag {
    int tag;
};
struct Tagged : Tag {
    int more;
    virtual int kind(Spot *of);
};

struct Label {
    int size;
    virtual int letters(Spot *of);
    virtual int words(Spot *of);
};

// Two tables: the second base's own, and one with what is new here.
struct Both : Square, Label {
    int last;
    int words(Spot *of) override;
    virtual int both(Spot *of);
};

// The table at its start holds what is new here; the base is elsewhere.
struct Far : virtual Shape {
    int far;
    virtual int reach(Spot *of);
};

struct Holder {
    long long pad;
    Shape *shape;
    Both *both;
    Spot spot;
};

// A table that is no class's.
struct Table {
    int (**entries)(Table *, Spot *);
    Spot spot;
};

API int call_area(Shape *s, int unit) { return s->area(unit) + 1; }
API int call_move(Holder *h) {
    h->shape->move(&h->spot, 3);
    return h->spot.y;
}
API int call_next(Shape *s) { return s->next()->at.y; }
API int call_set(Shape *s) { return s->set(7) + 1; }
API int call_set_text(Shape *s) { return s->set("7") + 1; }
API int square_area(Square *s) { return s->area(2) + 1; }
API int square_next(Square *s) { return s->next()->length; }
API int square_side(Square *s, Holder *h) { return s->side(&h->spot) + 1; }
API int square_move(Square *s, Holder *h) {
    s->move(&h->spot, 1);
    return s->length;
}
API int tagged_kind(Tagged *t, Holder *h) { return t->kind(&h->spot) + t->more; }
API int both_both(Holder *h) { return h->both->both(&h->spot) + 1; }
API int both_words(Holder *h) { return h->both->words(&h->spot) + 1; }
API int label_words(Label *l, Holder *h) { return l->words(&h->spot) + l->size; }
API int far_reach(Far *f, Holder *h) { return f->reach(&h->spot) + f->far; }
API int table_call(Table *t) { return t->entries[1](t, &t->spot) + 1; }
API int next_sum(Shape *s) {
    Shape *next = s->next();
    return next->id + next->at.y;
}
API int next_length(Square *s) {
    Square *next = s->next();
    return next->length + next->at.y;
}
API int other_table(Shape *s, Shape *t) {
    // The object the table is of is not the one passed.
    typedef int (*Area)(Shape *, int);
    return (**(Area **)s)(t, 2) + 1;
}
API int destroy(Shape *s) {
    s->~Shape();
    return 1;
}

// Defined so that both compilers write the tables and the whole types.
int Shape::area(int unit) { return unit * id; }
void Shape::move(Spot *by, int steps) { at.x += by->x * steps; }
Shape *Shape::next() { return this; }
Shape::~Shape() { id = 0; }
int Shape::set(int to) { return id = to; }
int Shape::set(const char *to) { return id = to[0]; }
int Square::area(int unit) { return unit * length; }
Square *Square::next() { return this; }
int Square::side(Spot *of) { return of->x + length; }
int Tagged::kind(Spot *of) { return of->x + more; }
int Label::letters(Spot *of) { return of->y; }
int Label::words(Spot *of) { return of->x; }
int Both::words(Spot *of) { return of->x + last; }
int Both::both(Spot *of) { return of->y + last; }
int Far::reach(Spot *of) { return of->y + far; }

void operator delete(void *) noexcept {}
void operator delete(void *, decltype(sizeof 0)) noexcept {}
extern "C" int _fltused = 0;
#ifndef _MSC_VER
// The runtime's names the tables of types need.
extern "C" void __cxa_pure_virtual() {}
#endif
