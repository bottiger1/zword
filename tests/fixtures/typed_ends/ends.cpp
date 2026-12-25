// Conditions and shared branch ends, read with types; see README.md.
#ifdef _MSC_VER
#define X extern "C" __declspec(dllexport)
#define N __declspec(noinline)
extern "C" int _fltused = 0;
#else
#define X extern "C" __attribute__((visibility("default")))
#define N __attribute__((noinline))
#endif

struct Shape {
    virtual int area(int scale);
    virtual int sides(int limit);
    Shape *next;
    Shape *inner;
    int kind;
    int size;
    float at[3];
};

volatile int sink;
Shape *shown;

N int Shape::area(int scale) { return kind * scale + sink; }
N int Shape::sides(int limit) { return size - limit + sink; }
X N int busy(int v) { sink = v; return sink; }
X N void note(int v) { sink = v; }
X N void release(Shape *s, int v) { s->size = v; sink = v; }

// A pointer compared with null behind `&&`.
X int compared(Shape *s, int k)
{
    Shape *n = s->inner;
    if (k > 3) {
        int r = busy(k);
        if (r != 0 && k != 7 && n != 0) {
            r = n->area(k);
            if (r == 1)
                return r;
        }
        note(r);
        return 0;
    }
    if (n == 0)
        return k == 2;
    return n->sides(k);
}

// A pointer loaded in the condition.
X int loaded(Shape *s, int k)
{
    Shape *n;
    if (s != 0 && (n = s->inner) != 0) {
        k = n->area(k);
        note(n->size + k);
    } else {
        note(k);
    }
    return busy(k + 1);
}

// Each step leaves a constant for the end.
X int far_off(Shape *s, const float *to)
{
    bool far = false;
    const float *at = s->at;
    int r = busy(1);
    for (int i = 0; i < 3; i++) {
        float d = to[i] - at[i];
        if (d > 40.0f) {
            far = true;
        } else if (!(d > 30.0f)) {
            release(s, 0);
            return r;
        }
    }
    if (!far)
        release(s, 0);
    return r;
}

// The same without the loop.
X void far_each(Shape *s, const float *to)
{
    const float *at = s->at;
    bool far = false;
    float d = to[0] - at[0];
    if (d > 40.0f)
        far = true;
    else if (d <= 30.0f) {
        release(s, 0);
        return;
    }
    d = to[1] - at[1];
    if (d > 40.0f)
        far = true;
    else if (d <= 30.0f) {
        release(s, 0);
        return;
    }
    d = to[2] - at[2];
    if (d > 40.0f)
        far = true;
    else if (d <= 30.0f) {
        release(s, 0);
        return;
    }
    if (!far)
        release(s, 0);
}

// A way out of a loop with a test before it.
X int marked(Shape *s, int k)
{
    while (s) {
        int r = s->kind;
        if (r != 0) {
            if (busy(r) != 0) {
                int m;
                switch (r) {
                case 1: m = 10; break;
                case 2: m = 33; break;
                case 3: m = 35; break;
                case 4: m = 77; break;
                default: m = 0;
                }
                note(m);
            }
            s->size = r;
            release(s, k);
            if (r == 7)
                note(11);
            break;
        }
        s = s->next;
    }
    return busy(9);
}
