// A function that returns a vector on one path and jumps to a function
// returning a float on the other.
typedef float v4 __attribute__((vector_size(16)));

__attribute__((noinline, visibility("hidden"))) float triple(float x) {
    return x * 3.0f;
}

typedef v4 (*as_vector)(float);

__attribute__((noinline)) v4 scale(v4 v, float x) {
    if (x > 1.0f)
        return v * x;
    return ((as_vector)triple)(x);
}

__attribute__((noinline)) float sum(v4 v, float x) {
    v4 r = scale(v, x);
    return r[0] + r[2];
}

int entry(void) { return 1; }
