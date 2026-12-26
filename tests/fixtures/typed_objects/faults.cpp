// What a handler finds in the frame where a load in the middle faults.
#define EX extern "C" __declspec(dllexport)
#define NI __declspec(noinline)
struct Marks {
    volatile float first;
    int count;
    volatile float room[12];
    volatile float at;
};
volatile int sink;
NI void init(Marks *m) {
    m->first = 1;
    m->count = sink;
}
NI void use(float v) { sink = (int)v; }

EX float stepped(float *p) {
    Marks m;
    init(&m);
    __try {
        m.at = 3;
        float v = p[2];
        m.at = 4;
        m.room[3] = v;
        use(2);
    } __except (1) {
        return m.at;
    }
    init(&m);
    return m.first;
}

EX float summed(float *p, float *q) {
    Marks m;
    init(&m);
    __try {
        m.at = p[0] * p[1];
        m.at = m.at + q[0] * q[1];
        use(2);
    } __except (1) {
        return m.at;
    }
    init(&m);
    return m.first;
}

EX float ended(float *p) {
    Marks m;
    init(&m);
    __try {
        m.at = 3;
        float v = p[2];
        m.at = 4;
        m.room[3] = v;
    } __finally {
        use(m.at);
    }
    init(&m);
    return m.first;
}

EX float alone(float *p) {
    Marks m;
    init(&m);
    m.at = 3;
    float v = p[2];
    m.at = 4;
    m.room[3] = v;
    init(&m);
    return m.first;
}
