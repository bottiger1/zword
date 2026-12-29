// A function that returns nothing, whose store of two floats g++ makes in
// XMM0: the register holds a vector of its lanes when the function returns.
#define API extern "C" __attribute__((visibility("default")))

struct Pair {
    int tag;
    float x, y;
};

API void put_pair(Pair &p, float x, float y, int n) {
    float before = p.x;
    p.x = x;
    p.y = before * y;
}

// Both numbers stay in their registers.
API void put_both(Pair &p, float x, float y) {
    p.x = x;
    p.y = y;
}

// The second register is the whole vector: no `float` for the parameter.
API void fill(float *p, float v) {
    p[0] = v * 0.5f;
    p[1] = v;
    p[2] = v + v;
    p[3] = v * 3.0f;
}
