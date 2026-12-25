// Numbers in XMM registers that stand in two argument positions of a virtual
// call, by intent or because one of them is left from a compare or meant for
// another call. Built by build.sh into copied_numbers.dll.
#define API extern "C" __declspec(dllexport)

struct Sink {
    virtual void both(float a, float b, int c);
    virtual void mixed(int a, int b, float c);
    virtual void pair(int a, float b);
    virtual void ints(int a, int b);
    virtual void one(float a);
    virtual void same(float a, float b);
    float a, b, c;
    int n;
    Sink *next;
};

// XMM0 is loaded for the compare and copied to XMM2: RCX is the object.
API void compared_then_passed(Sink *s) {
    if (s->a > s->b) s->next->pair(0, s->a);
    else s->next->both(1.0f, s->b, 1);
    s->n = 1;
}

// XMM1 is loaded for the compare and for `one`, and copied to XMM3 for
// `mixed`, whose first number is RDX.
API void one_of_two_calls(Sink *s, int i) {
    if (s->b == 1.0f || i == 2) s->one(1.0f);
    else s->mixed(i, 1, 1.0f);
    s->n = 1;
}

// XMM3 is loaded for `mixed` and copied to XMM1 for `one`.
API void other_of_two_calls(Sink *s, int i) {
    float t = s->b;
    int k = s->n;
    if (k == 3) s->one(t);
    else s->mixed(k, i, t);
    s->n = 1;
}

// Compared and passed twice.
API void compared_and_passed_twice(Sink *s) {
    float t = s->b;
    if (t > 2.0f) s->n = 1;
    s->same(t, t);
    s->n = 2;
}

// Passed twice, by name and as a constant; RDX holds what was tested.
API void passed_twice(Sink *s, int *i) {
    if (*i > 4) s->n = 1;
    s->same(s->c, s->c);
    s->same(3.0f, 3.0f);
    s->n = 2;
}

// Compared after the copies were made.
API int passed_then_compared(Sink *s) {
    float t = s->c;
    s->same(t, t);
    return t > 1.0f;
}

API void in_a_loop(Sink *s, int i) {
    for (int k = 0; k < s->n; k++) {
        if (s->next[k].a == 1.0f) s->next[k].one(1.0f);
        else s->next[k].mixed(i, 1, 1.0f);
    }
}

// RDX holds what the function tested, which is no argument of the call.
API void after_a_tested_register(Sink *s, Sink *t) {
    if (t->n > 20) {
        s->same(4.0f, 4.0f);
        s->n = t->n;
    }
}
