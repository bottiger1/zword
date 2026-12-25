// Results and arguments in XMM registers: what a function returns where its
// paths leave different things in XMM0, what a call through a table takes
// where two registers of a position hold a value, and constants of 16 bytes.
#include <emmintrin.h>
#include <stdlib.h>
#include <string.h>

#define API extern "C" __declspec(dllexport)
#define APART __declspec(noinline)

int errors;
double table_a[4] = {1.0, 2.0, 3.0, 4.0};

API APART double report(double x) {
    errors++;
    return x + x;
}

// Every path returns a double: the first parameter as it came, what `report`
// returned, a quotient, a constant.
API double join_paths(double y, double x) {
    if (y == 0.0) return y;
    if (x != x) return report(x);
    if (x > 100.0) return 1.5;
    double q = y / x;
    for (int i = 0; i < 4; i++) q = q * table_a[i] + 0.25;
    return q;
}

struct Item {
    int kind;
    float weight;
    float scale;
};

// `weight` is read by the comparison as well as returned.
API float item_weight(const Item *item, float least) {
    if (!item) return least;
    if (item->weight > least) return item->weight;
    return item->scale * least + 1.0f;
}

// Counter-cases. The sum is a leftover of the store; the result is an int.
API int count_and_store(float *out, float a, float b) {
    float sum = a * b + 1.0f;
    *out = sum;
    return sum > 2.0f ? 3 : 4;
}

// Returns nothing: the product was made for the store.
API void only_store(float *out, float a, int c) {
    if (c) *out = a * 3.0f;
}

struct Maker {
    virtual void *box(const float *half);
    virtual void *round(float radius, float height);
    virtual void *flat(int kind, float size);
    int state;
};

void *Maker::box(const float *half) { return &state + (int)half[0]; }
void *Maker::round(float radius, float height) { return &state + (int)(radius * height); }
void *Maker::flat(int kind, float size) { return &state + kind * (int)size; }

struct Shape {
    int pad[2];
    int kind;
    int axis;
    float a;
    float b;
};

// The second parameter of `round` is in XMM1; RDX still holds the kind the
// switch read.
API void *make_shape(Maker *maker, const Shape *shape) {
    long long kind = shape->kind;
    if ((unsigned long long)kind > 12) return 0;
    switch (kind) {
    case 0: return maker->box(&shape->a);
    case 3: return (char *)maker->round(1.0f, 1.0f) + 1;
    case 5: return (char *)maker->round(1.0f, 1.0f) + 2;
    case 7: return (char *)maker->flat((int)kind, shape->a) + 3;
    case 9: return (char *)maker->round(shape->b, shape->a) + 4;
    case 11: return (char *)maker->flat(shape->axis, shape->b) + 5;
    }
    return 0;
}

struct Fields {
    unsigned char bytes[4];
    int number;
    float real;
    double wide;
    bool flag;
};

// `atof` returns a double; one of the writes through `data` is a float.
API int read_field(const char *text, void *data, const int *where, int kind) {
    char *at = (char *)data + where[0];
    if (kind == 1) *(float *)at = (float)atof(text);
    else if (kind == 2) *(int *)at = atoi(text);
    else if (kind == 3) *(unsigned char *)at = (unsigned char)atoi(text);
    else return 0;
    *((unsigned char *)data + 0x109) = 1;
    return 1;
}

API double parsed_twice(const char *text) { return atof(text) * 2.0; }

struct Row { float v[4]; };
struct Matrix { Row rows[3]; };

// Constants of 16 bytes: the rows of a unit matrix, and four different numbers.
API void reset(Matrix *m, Row *extra) {
    const Matrix unit = {{{{1, 0, 0, 0}}, {{0, 1, 0, 0}}, {{0, 0, 1, 0}}}};
    *m = unit;
    const Row other = {{0.5f, -2.0f, 0.1f, 3.0f}};
    *extra = other;
}

// Copies of constants the compiler keeps as 16 bytes of read-only data.
API void copy_constants(float *to) {
    _mm_storeu_ps(to, _mm_setr_ps(0.0f, 0.0f, 1.0f, 0.0f));
    _mm_storeu_ps(to + 4, _mm_setr_ps(0.5f, -2.0f, 0.1f, 3.0f));
    _mm_storeu_pd((double *)to + 4, _mm_setr_pd(0.1, 4.0));
    _mm_storeu_si128((__m128i *)to + 3, _mm_setr_epi32(1, 2, 3, 4));
}

__declspec(align(16)) float writable[4] = {1.0f, 2.0f, 3.0f, 4.0f};

// A constant in a section the program may write is no constant.
API void copy_writable(Row *to) { _mm_storeu_ps(to->v, _mm_load_ps(writable)); }
API void change_writable(float x) { writable[1] = x; }

API Maker *new_maker() { static Maker maker; return &maker; }

float kept;

API APART void keep(float x) { kept = x; }

// Counter-cases: XMM0 still holds what `keep` was given, and no result.
API void hand_over(float x) {
    if (x > 0.0f) keep(x * 2.0f);
    errors++;
}

API void hand_over_last(float x, int c) {
    if (c) {
        errors++;
        keep(x * 2.0f + 1.0f);
        errors += c;
    }
}

// XMM1 is compared before the call and RDX still holds `shape`: nothing in
// the code says which of the two the callee takes.
API void *tested_first(Maker *maker, const Shape *shape) {
    float radius = shape->a;
    if (radius > 2.0f) errors++;
    return maker->round(radius, shape->b);
}

API void *tested_and_kept(Maker *maker, const Shape *shape) {
    float radius = shape->a + shape->b;
    if (radius > 2.0f) errors++;
    return (char *)maker->round(radius, shape->b) + 1;
}
