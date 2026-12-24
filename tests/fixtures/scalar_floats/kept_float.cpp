/* A float parameter GCC keeps in EBP over a call at -O1. Built by build.sh. */
struct Block {
    int count;
    float low, values[12], high;
};

static __attribute__((noinline)) float doubled_less(const float *p, float v) {
    return *p * 2.0f - v;
}

static inline const float &larger(const float &a, const float &b) { return a < b ? b : a; }
static inline const float &smaller(const float &a, const float &b) { return b < a ? b : a; }

extern "C" __attribute__((visibility("default"))) int clamped_over_a_call(Block *b, float x) {
    float start = -1.0f;
    float end = doubled_less(&start, b->high) + start;
    b->values[10] = b->high - end;
    float within = smaller(larger(x, 0.0f), 1.0f);
    return b->count + (within > b->low);
}
