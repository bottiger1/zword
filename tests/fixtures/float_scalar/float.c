/* Scalar SSE arithmetic, compares and conversions, compiled for the
   float_scalar fixture (see README.md). */

struct point {
    float x;
    float y;
    double weight;
};

float lerp(float a, float b, float t) { return a + (b - a) * t; }

double norm(const double *v) {
    return __builtin_sqrt(v[0] * v[0] + v[1] * v[1] + v[2] * v[2]);
}

int clamp_to_int(float x) {
    if (x < 0.0f)
        return 0;
    if (x > 255.0f)
        return 255;
    return (int)x;
}

int same(float a, float b) { return a == b; }
int differ(float a, float b) { return a != b; }
int below(double a, double b) { return a < b; }
int at_most(float a, float b) { return a <= b; }
int not_below(float a, float b) { return !(a < b); }

int pick_equal(float a, float b, int *out) {
    if (a == b) {
        *out = 1;
        return 7;
    }
    return 3;
}

int pick_differ(double a, double b, int *out) {
    if (a != b) {
        *out = 2;
        return 9;
    }
    return 4;
}

float smaller(float a, float b) { return a < b ? a : b; }
double larger(double a, double b) { return a > b ? a : b; }
double widen_add(float a, double b) { return a + b; }
float from_ints(int i, long long l) { return (float)i + (float)l; }
float narrow(double d) { return (float)d; }
float negate(float x) { return -x; }
float magnitude(float x) { return __builtin_fabsf(x); }

void scale(struct point *p, float by) {
    p->y = p->x * by + 0.5f;
    p->weight = p->weight / (double)by;
}

int entry(void) { return 0; }
