// Functions that are one with several symbols, as g++ makes those of equal
// code (-fipa-icf). The aliases are explicit here, so that each version does.
struct Clock { float at; __attribute__((noinline)) float now() const; __attribute__((noinline)) void stop(); };
struct Timer { float at; __attribute__((noinline)) float current() const __attribute__((alias("_ZNK5Clock3nowEv"))); __attribute__((noinline)) void halt() __attribute__((alias("_ZN5Clock4stopEv"))); };
extern "C" __attribute__((visibility("default"))) float ticks;
float ticks;
float Clock::now() const { return ticks * ticks + 3.0f; }
void Clock::stop() { ticks = ticks * 5.0f; }
#define EXPORT extern "C" __attribute__((visibility("default")))
struct Two { int pad; Clock clock; Timer timer; };
EXPORT float use_now(Two *p) { return p->clock.now() + 1.0f; }
EXPORT float use_current(Two *p) { return p->timer.current() + 2.0f; }
EXPORT void use_halt(Two *p) { p->pad = 1; p->timer.halt(); p->pad = 2; }
EXPORT void use_stop(Two *p) { p->pad = 1; p->clock.stop(); p->pad = 2; }
