// Y1 round 5: make a base with no vtable "known dynamic" with a fake primary table, then put a fake
// secondary header of the derived class after its only table.
// R : A, P   (P is plain data at 0x10; R's group is its primary table alone)
// fakeP = {0, &typeid(P), &pfun}: shaped like P's own primary table (offset 0, P's typeinfo).
// shaped = {&twin, -16, &typeid(R)}: twin, then a header of R for a base at 0x10.
// -DCHAIN: P : PB (both plain data); the fake primary names PB instead, so P is "known" only via PB.
// -DTILIST: instead of fakeP, a plain list {nullptr, &typeid(P), nullptr} read by tname().
// -DNOFAKE: control without fakeP (podbase's R).
// -DFOLD: twin has the body of R::r (gold --icf=all folds them).
// g++ -O2 -fPIC -shared -fvisibility=hidden -ffunction-sections -fdata-sections -fno-exceptions
//   -fno-devirtualize-speculatively [-fuse-ld=gold -Wl,--icf=all] ; strip
#include <stdint.h>
#include <typeinfo>
#define EXPORT extern "C" __attribute__((visibility("default")))
struct A {
    virtual int a() const;
    long x = 1;
};
int A::a() const { return (int)x + 11; }
#ifdef CHAIN
struct PB { long pb = 7; };
struct P : PB { long p = 8; };
#define FAKE_TI typeid(PB)
#else
struct P { long p = 8; long q = 9; };
#define FAKE_TI typeid(P)
#endif
struct R : A, P {
    int a() const override;
    virtual int r() const;
    int w = 4;
};
int R::a() const { return w * 16 + (int)x; }
int R::r() const { return w * 17 - (int)x; }
static R robj;
struct W { void *vp; long x; long p; long q; int w; };
#ifdef FOLD
static int twin(const W *o) { return o->w * 17 - (int)o->x; }
#else
static int twin(const W *o) { return o->w * 23 + 4; }
#endif
static int pfun(const void *p) { return ((const int *)p)[0] + 99; }
#if defined(TILIST)
// an ordinary null-terminated list of type_info pointers, read by code
static const std::type_info *const tlist[] = {nullptr, &typeid(P), nullptr};
EXPORT const char *tname(int i) { return tlist[i] ? tlist[i]->name() : ""; }
#endif
#if !defined(NOFAKE) && !defined(TILIST)
__attribute__((aligned(8))) static const void *const fakeP[] = {(const void *)0, &FAKE_TI, (const void *)&pfun};
static const void *const *volatile keepP = fakeP + 2;
#endif
__attribute__((aligned(8))) static const void *const shaped[] = {(const void *)&twin, (const void *)(intptr_t)-16,
                                                                  &typeid(R)};
static const void *const *volatile keep = shaped + 1;
EXPORT A *make() { return &robj; }
EXPORT int run(A *p, const W *w) {
#if !defined(NOFAKE) && !defined(TILIST)
    return p->a() + ((int (*)(const W *))keep[-1])(w) + ((int (*)(const void *))keepP[0])(w);
#else
    return p->a() + ((int (*)(const W *))keep[-1])(w) + pfun(w);
#endif
}
