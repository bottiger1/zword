// Calls through tables of functions nothing in the image describes: virtual
// functions without run-time type information, and tables written by hand.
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
    virtual short height();
    virtual long long wide(long long by, int unit);
    virtual float scale(float by);
    virtual bool hit(int x);
    virtual int many(int a, int b, int c, int d, int e, int f);
};

struct Holder {
    long long pad;
    Shape *shape;
    Spot spot;
};

// A table that is no class's and not at the start.
struct Stream;
struct Codec {
    int version;
    int (*open)(Stream *s, int mode);
    void (*close)(Stream *s);
    long long (*seek)(Stream *s, long long to, int from);
    int (*spare[2])(Stream *s);
};
struct Stream {
    long long tag;
    const Codec *codec;
    int state;
    int (*notify)(Stream *s, int what);
};

API int call_area(Shape *s, int unit) { return s->area(unit) + 1; }
API int call_move(Holder *h) {
    h->shape->move(&h->spot, 3);
    return h->spot.y;
}
API int call_next(Shape *s) { return s->next()->at.y; }
API int call_height(Shape *s) { return s->height() + 1; }
API long long call_area_wide(Shape *s) { return (long long)s->area(5) + s->id; }
API unsigned long long call_area_zero(Shape *s) { return (unsigned)s->area(5) + 1ull; }
API long long call_wide(Shape *s, long long by) { return s->wide(by, 2) + by; }
API float call_scale(Shape *s, float by) { return s->scale(by) + by; }
API int call_hit(Shape *s, int x) { return s->hit(x) ? x : 7; }
API int call_many(Shape *s) { return s->many(1, 2, 3, 4, 5, 6) + 1; }
API int twice(Shape *s) {
    int a = s->area(1);
    return a + s->area(2);
}
API int tail_area(Shape *s, int unit) { return s->area(unit); }
API void tail_move(Holder *h) { h->shape->move(&h->spot, 9); }
API int stream_open(Stream *s, int mode) { return s->codec->open(s, mode | 1) + s->state; }
API int stream_close(Stream *s) {
    s->codec->close(s);
    return s->state;
}
API long long stream_seek(Stream *s, long long to) { return s->codec->seek(s, to, 1) + 1; }
API int stream_spare(Stream *s) { return s->codec->spare[1](s) + 1; }
API int stream_notify(Stream *s) { return s->notify(s, 4) + 1; }
API int stream_checked(Stream *s, int mode) {
    int (*open)(Stream *, int) = s->codec->open;
    if (!open)
        return -1;
    return open(s, mode) + 1;
}
API int other_object(Shape *s, Shape *t) {
    // The object the table is of is not the one passed.
    typedef int (*Area)(Shape *, int);
    return (**(Area **)s)(t, 2) + 1;
}

// Defined so that both compilers write the table.
int Shape::area(int unit) { return unit * id; }
void Shape::move(Spot *by, int steps) { at.x += by->x * steps; }
Shape *Shape::next() { return this; }
short Shape::height() { return (short)at.y; }
long long Shape::wide(long long by, int unit) { return by * unit + id; }
float Shape::scale(float by) { return by * (float)id; }
bool Shape::hit(int x) { return x == at.x; }
int Shape::many(int a, int b, int c, int d, int e, int f) { return a + b * c + d * e + f + id; }

API int codec_open(Stream *s, int mode) { return s->state = mode; }
API void codec_close(Stream *s) { s->state = 0; }

#ifdef _MSC_VER
extern "C" int _fltused = 0;
#endif
