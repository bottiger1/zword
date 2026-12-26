// See README.md. Every function is exported; none is ever run.
#define API extern "C" __declspec(dllexport)
#define CALL extern "C" __declspec(dllexport) __declspec(noinline)

volatile int g_step;
volatile float g_number;

struct Item {
    int id;
    float weight, height;
};

CALL void may_throw(int step) {
    g_step = step;
    if (step == 77)
        throw step;
}
CALL void put(float number) { g_number = number; }

// The catch gives the register of the constant another value.
API float changed(Item *item, int step) {
    float v = 25.0f;
    try {
        may_throw(step);
    } catch (int) {
        v = 3.0f;
    }
    put(v);
    put(v);
    item->weight = v;
    return v;
}
API double changed_wide(Item *item, int step) {
    double v = 0.5;
    try {
        may_throw(step);
    } catch (...) {
        v = -1.0;
        may_throw(1);
    }
    put((float)v);
    item->weight = (float)(v * item->height);
    return v;
}

// Nothing is caught: the constant is the same at each use.
API float unchanged(Item *item, int step) {
    float v = 25.0f;
    may_throw(step);
    put(v);
    may_throw(step + 1);
    put(v);
    item->weight = v;
    return v;
}
