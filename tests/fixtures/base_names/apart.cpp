// A direct call of a virtual function whose code is that of an unrelated
// class's. Built by build.sh. Never run.
inline void *operator new(unsigned long, void *at) { return at; }
#define EXPORT extern "C" __attribute__((visibility("default")))
#define NOINLINE __attribute__((noinline))
extern "C" {
volatile int state;
NOINLINE int probe(int a) { state += a; return state; }
}
struct Lamp {
    int seen;
    NOINLINE virtual int light(int a);
};
struct Pump {
    int seen;
    NOINLINE virtual int push(int a);
};
int Lamp::light(int a) { return probe(a + seen) * 2; }
int Pump::push(int a) { return probe(a + seen) * 2; }
EXPORT void set_lamp(void *at) { new (at) Lamp(); }
EXPORT void set_pump(void *at) { new (at) Pump(); }
EXPORT int use_push(Pump *pump) { return pump->Pump::push(3) + 1; }
