// A number that lies in XMM0 or XMM1 at a call that does not take it. Built
// by build.sh into stray_numbers.so (GCC).
#define API extern "C" __attribute__((visibility("default")))

struct Thing {
    virtual bool steep(int);
    virtual void say(float);
    virtual void say(float, float);
    virtual Thing *self();
};
struct Slot { Thing *held; int serial; };
extern Slot *slots;
static inline Thing *found(unsigned bits) {
    Slot *slot = &slots[bits == 0xffffffff ? 0x1fff : bits & 0xffff];
    return slot->serial == (bits >> 16) ? slot->held : 0;
}

// 1.0f is loaded before the comparisons: the paths without a call return it.
API float step_down(const unsigned *of) {
    if (*of == 0) return 1.0f;
    Thing *on = found(*of);
    if (on == 0) return 1.0f;
    return on->steep(3) ? 10.0f : 2.6f;
}

// The 0 returned where nothing is drawn is in XMM0 before the comparison.
extern "C" int *prepared(const float *p);
extern "C" int rolled(int low, int high);
API float drawn(const float *p, int k) {
    int *list = prepared(p);
    float r = 0;
    if (list[k] > 0) r = p[rolled(0, list[k] - 1)];
    return r;
}

// `emitted` takes one number, `loud`. `announced` holds it in XMM1 and copies
// it; `reported` compares it as a double, in XMM1.
extern "C" int emitted(const void *from, int id, float loud, int level);
extern float volume, now, until;
extern unsigned owner;
API int announced(Thing *from, int id) {
    float loud = volume;
    if (now <= until && found(owner) != (from ? from->self() : 0)) loud *= 0.3;
    if (loud > 0.05) return emitted(from, id, loud, 75);
    return -1;
}
API int reported(Thing *from, int id, float at) {
    float loud = volume * at;
    if (loud > 0.05) return emitted(from, id, loud, 75);
    return -1;
}

// Arguments without doubt.
API void told(Thing *t) { t->say(1.0f); }
API void told_twice(Thing *t, const float *p) { t->say(p[0] * 2, p[0] * 2); }
API float told_first(Thing *t, float x) {
    if (x < 0) return x;
    t->say(x * 2);
    return 1.0f;
}

// The counter is left in RAX, the last product in XMM1.
API __attribute__((optimize("O1")))
float product(const float *a, const float *b) {
    float s = 0;
    for (int i = 0; i < 4; i++) s += a[i] * b[i];
    return s;
}
