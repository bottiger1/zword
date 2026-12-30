// Results a loop makes: a running value the loop alone reads, beside a counter
// in RAX. Built by build.sh into running_results.dll (MSVC) and
// running_results.so (GCC), both without names of the inner functions.
#ifdef _MSC_VER
#define API extern "C" __declspec(dllexport)
#define APART static __declspec(noinline)
extern "C" int _fltused = 0;
#else
#define API extern "C" __attribute__((visibility("default")))
#define APART static __attribute__((noipa))
#endif

// The sum is read by its own loop alone; one path returns a constant.
API float edge_sum(const float *p, int n) {
    float sum = 0;
    if (n <= 0) return 0;
    for (int i = 0; i < n; i++) sum += p[i * 2] * p[i * 2 + 3] - p[i * 2 + 1] * p[i * 2 + 2];
    return sum * 0.5f;
}

// Both numbers are stored too; the difference is made for the return.
API float spring_step(float *s, float target, float dt) {
    float at = s[0], speed = s[1];
    for (int i = 0; i < 3; i++) {
        speed += ((target - at) * 20.0f - speed * 4.0f) * dt;
        at += speed * dt;
    }
    s[0] = at;
    s[1] = speed;
    return target - at;
}

// The counter is stored, and stands in EAX at the return.
API double root_between(double low, double high, int *rounds) {
    int n = 0;
    while (high - low > 1e-6 && n < 60) {
        double middle = (low + high) * 0.5;
        if (middle * middle - 2 < 0) low = middle; else high = middle;
        n++;
    }
    *rounds = n;
    return low;
}

// The largest magnitude, with the sign of the number that had it.
API float peak(const float *a, int n) {
    float best = 0;
    int negative = 0;
    for (int i = 0; i < n; i++) {
        float size = a[i] < 0 ? -a[i] : a[i];
        if (size > best) {
            best = size;
            negative = a[i] < 0;
        }
    }
    return negative ? -best : best;
}

// One path returns the stored sum, the others a constant.
API float capped_sum(float *p, int n, float k) {
    float sum = 0;
    for (int i = 0; i < n; i++) {
        sum += p[i] * k;
        if (sum > 50) sum -= 50;
    }
    p[n] = sum;
    return sum < 0.1f ? 0.1f : sum > 10 ? 10 : sum;
}

// No number is returned: what the loops compare and store is left in XMM0.
API int count_over(const float *a, int n, float limit) {
    float sum = 0;
    int over = 0;
    for (int i = 0; i < n; i++) {
        sum += a[i];
        if (sum > limit) over++;
    }
    return over;
}
API void scale_all(float *a, int n, float k) {
    for (int i = 0; i < n; i++) a[i] = a[i] * k + 1;
}

// Two registers: under System V a structure of a double and an integer is in
// XMM0 and RAX, one of three floats in XMM0 and XMM1.
struct Mean { double sum; long long count; };
API Mean mean_of(const double *a, long long n) {
    Mean m = {0, 0};
    do {
        m.sum += a[m.count];
        m.count++;
    } while (m.count < n);
    return m;
}
struct Point { float x, y, z; };
API Point middle(const float *a, int n) {
    Point p = {0, 0, 0};
    for (int i = 0; i < n; i++) {
        p.x += a[i * 3];
        p.y += a[i * 3 + 1];
        p.z += a[i * 3 + 2];
    }
    return p;
}

int calls;
APART float larger(float a, float b) { calls++; return a > b ? a : b; }
APART float smaller(float a, float b) { calls++; return a < b ? a : b; }
APART Point scaled(Point p, float k) {
    calls++;
    Point r = {p.x * k, p.y * k, p.z * k};
    return r;
}
APART float along(float k, Point p) { calls++; return p.x * k + p.y - p.z; }

// What the first call returns is the first argument of the second.
API float clamped(float a, float b, float x) {
    float t = smaller(larger((x - a) / (b - a), 0.0f), 1.0f);
    return t * t * (3 - 2 * t);
}
// What the first call returns in XMM0 and XMM1 is moved to XMM1 and XMM2.
API float stretched(const Point *p, float k) { return along(k + 1, scaled(*p, k)); }

#ifdef _MSC_VER
// Nothing uses x and y after the loops: cl keeps their computation all the
// same, and leaves a number in XMM0 beside the int in EAX.
APART void first_step(int *s) { s[1]++; }
APART void second_step(int *s) { s[2]++; }
APART int counted(int *s) { return s[1] * s[2]; }
API int turned(int *s, float x, float y) {
    for (int i = 0; i < *s; i++) { float w = x; first_step(s); x = y; y = w; }
    int all = counted(s);
    for (int i = 0; i < *s; i++) { float w = x; second_step(s); x = y * 0.5f; y = w; first_step(s); }
    return all;
}
#else
struct Tally { double value; long count; };
// The count is copied to RAX first, and the conversion reads the copy.
API Tally mean(const double *a, long n) {
    double sum = 0;
    for (long i = 0; i < n; i++) sum += a[i];
    return {sum / n, n};
}
// As built without optimization: XMM1 holds `z` at the return, behind the call
// of __stack_chk_fail.
API __attribute__((optimize("O0"), stack_protect))
Point checked(const float *a, int n) {
    Point p = {0, 0, 0};
    for (int i = 0; i < n; i++) {
        p.x += a[i];
        p.z -= a[i];
    }
    return p;
}
// The second half is the argument that lies in XMM1 already: no instruction
// writes it. `carried` does not read it, `handed` does and has a caller here
// that reads both halves, `sheared` does and has none.
struct Duo { double first, second; };
API __attribute__((optimize("O3")))
Duo carried(double, double second, const double *a, int n) {
    Duo both = {0, second};
    for (int i = 0; i < n; i++) both.first += a[i];
    return both;
}
extern "C" __attribute__((visibility("protected"), noipa, optimize("O3")))
Duo handed(double, double second, const double *a, int n) {
    Duo both = {0, second};
    for (int i = 0; i < n; i++) both.first += a[i] * second;
    return both;
}
API double spread(const double *a, int n) {
    Duo both = handed(0, a[1], a, n);
    return both.first - both.second;
}
API Duo sheared(Duo both, const double *a, int n) {
    for (int i = 0; i < n; i++) both.first += a[i] * both.second;
    return both;
}
// The entry is the result; the least distance is left in XMM0.
struct Entry { float x; Entry *next; };
API __attribute__((optimize("Os")))
Entry *nearest(Entry *list, const float *at) {
    Entry *best = 0;
    float least = 1e30f;
    for (; list; list = list->next) {
        float off = list->x - at[0], size = off * off;
        if (size < least) { least = size; best = list; }
    }
    return best;
}
// A constant is loaded for the return; the only caller reads it.
APART float fixed() { return 3.0f; }
API float raised(float x) { return fixed() * x + 1; }
// What a library function returns is the argument of the next.
#include <math.h>
API float slope(float x) { return tanf(acosf(x)) * 5.0f; }
// `emitted` takes one number, `loud`. It is held in XMM1 and copied to XMM0
// for the call, so XMM1 holds it still.
struct Voice {
    virtual int pick(int low, int high);
    virtual Voice *owner() { return this; }
};
extern "C" int rolled(int low, int high);
int Voice::pick(int low, int high) { return rolled(low, high); }
extern "C" int emitted(const void *from, int id, float loud, int level, int flags, int pitch);
struct Slot { Voice *held; int serial; };
struct Handle {
    unsigned bits;
    Voice *get() const {
        if (bits == 0xffffffff) return 0;
        extern Slot *slots;
        Slot *slot = &slots[(int)bits & 0x1fff];
        return slot->serial == (bits >> 16) ? slot->held : 0;
    }
};
extern Voice *voice;
extern float volume, now;
struct Gate {
    float until;
    Handle own;
    bool open(Voice *o) { return now > until || own.get() == o; }
};
extern Gate gate;
API int announced(Voice *from, int id) {
    float loud = volume;
    int pitch = 100, sent = -1;
    if (voice->pick(0, 1)) pitch = voice->pick(0, 6) + 98;
    if (!gate.open(from ? from->owner() : 0)) loud *= 0.3;
    if (loud > 0.05) sent = emitted(from, id, loud, 75, 0, pitch);
    return sent;
}
#endif
