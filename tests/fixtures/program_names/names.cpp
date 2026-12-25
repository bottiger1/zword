// Objects of the program with the names the readable text gives the function's
// own frame (`frame`) and values (`v5`). A store in one of them is a store in
// memory, which another pointer may reach: what was loaded before it is what
// memory held before it. Built by build.sh.
#ifdef _MSC_VER
#define NOINLINE static __declspec(noinline)
#define EXPORT extern "C" __declspec(dllexport)
extern "C" int _fltused = 1;
#else
#define NOINLINE static __attribute__((noinline))
#define EXPORT extern "C" __attribute__((visibility("default")))
#endif

struct Frame {
    float x, y;
    int n;
};
Frame frame;
float v41;
float *v42;

NOINLINE void fill(float *p, float v) {
    for (int i = 0; i < 4; i++)
        p[i] = v * i;
}

// `p` may be `&frame.x`.
EXPORT float frame_by_reference(float *p, Frame &frame) {
    float b[4];
    fill(b, 1.5f);
    float t = p[0];
    frame.x = 2.0f;
    return t * b[2];
}

EXPORT void frame_of_the_program(float *p, float *o, float v) {
    float a[4], b[4];
    fill(b, 2.0f);
    fill(a, b[1]);
    float t = p[0];
    frame.x = v * 2.0f;
    o[0] = t * b[2] + a[1];
}

// `p` may be `&v5`.
EXPORT double number_by_reference(double *p, double &v5, double &v6) {
    double t = p[0];
    v5 = v6 * 2.0;
    return t * p[1] + v6;
}

// `p` may be `&v41`.
EXPORT float number_of_the_program(float *p, float k) {
    float t = p[0];
    v41 = k * 3.0f;
    return t * p[2];
}

EXPORT float pointer_of_the_program(float *p, float k) {
    float t = p[0];
    *v42 = k * 3.0f;
    return t * p[2];
}

// Nothing in the function reads what it stores.
EXPORT void stores_by_reference(const float *p, float &v0, float &v1) {
    float t = p[0];
    v0 = p[1] * 3.0f;
    v1 = t * p[2];
}

EXPORT void stores_an_integer(const int *p, int &v1, int &v2) {
    v1 = p[0] + 7;
    v2 = p[1] ^ p[2];
}
