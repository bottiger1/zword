// Integers given to virtual functions. See README.md.
#ifdef _MSC_VER
#define API extern "C" __declspec(dllexport)
#else
#define API extern "C" __attribute__((visibility("default")))
#endif
struct Meter {
    int count; unsigned flags; short small; long long big;
    virtual int set(int to);
    virtual int mask(unsigned to);
    virtual int wide(long long to);
    virtual int name(const char *key, int to);
    virtual int mix(int one, unsigned two, long long three, int four);
    // Two of one name.
    virtual int pick(int to);
    virtual int pick(long long to);
    virtual int only(int to);
    virtual int only(int one, int two);
    virtual int log(const char *format, ...);
};
struct Clock : Meter { int hour; int set(int to) override; };
int Meter::set(int to) { return to; } int Meter::mask(unsigned to) { return to; } int Meter::wide(long long to) { return (int)(to >> 32); }
int Meter::name(const char *key, int to) { return *key + to; } int Meter::mix(int a, unsigned b, long long c, int d) { return a + b + (int)c + d; }
int Meter::pick(int to) { return to; } int Meter::pick(long long to) { return (int)(to >> 32); } int Meter::only(int to) { return to; } int Meter::only(int a, int b) { return a - b; }
int Meter::log(const char *format, ...) { return *format; } int Clock::set(int to) { return to + 1; }
API int a0(Meter *m) { return m->set(m->count) + 1; }
API int a1(Meter *m, Meter *o) { return m->name("k", o->count) + 1; }
API int a2(Clock *c) { return c->set(c->hour) + 1; }
API int a3(Meter *m, int k) { return m->set(k) + m->count; }
API int a4(Meter *m) { return m->mix(m->count, m->flags, m->big, m->small) + 1; }
API int b0(Meter *m) { return m->wide((unsigned)m->count) + 1; }
API int b1(Meter *m) { return m->wide(m->count) + 1; }
API int b2(Meter *m) { return m->pick((long long)(unsigned)m->count) + 1; }
API int b3(Meter *m) { return m->pick(m->count) + 1; }
API int b4(Meter *m) { return m->only(m->count) + 1; }
API int b5(Meter *m) { return m->log("%d", m->count) + 1; }
API int b6(Meter *m) { return m->set(m->small) + 1; }
API int b7(Meter *m) { return m->set((unsigned short)m->count) + 1; }
API void make(void *at) { struct Room { void *p; }; static Clock clock; *(Clock **)at = &clock; }
