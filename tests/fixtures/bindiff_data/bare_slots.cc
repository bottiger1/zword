// Two virtual functions of one code over tables that differ past the entries
// bs_r1 and bs_r2 read. `edit` swaps them in the virtual table and makes
// bs_c0 and bs_c1 each call the other. No table of bytes changes.
#define INNER __attribute__((noinline, noclone))
#define API extern "C" __attribute__((visibility("default")))
#define TABLE static __attribute__((used)) const unsigned char
inline void *operator new(unsigned long, void *at) noexcept { return at; }
TABLE bs_t1[16] = {75, 24, 28, 22, 25, 22, 86, 88, 12, 91, 97, 20, 91, 121, 93, 99};
TABLE bs_t2[16] = {75, 24, 28, 22, 25, 22, 86, 163, 12, 91, 97, 20, 91, 37, 93, 99};
struct __attribute__((visibility("hidden"))) Slots {
#ifdef EDIT
  virtual int two(unsigned);
  virtual int one(unsigned);
#else
  virtual int one(unsigned);
  virtual int two(unsigned);
#endif
  virtual int three(unsigned);
  int base;
};
INNER int Slots::one(unsigned i) { return bs_t1[i & 15] * 5 + bs_t1[(i >> 4) & 15] + 9; }
INNER int Slots::two(unsigned i) { return bs_t2[i & 15] * 5 + bs_t2[(i >> 4) & 15] + 9; }
INNER int Slots::three(unsigned i) { return i * 77 + base; }
API int bs_r1(void) { return *(const volatile unsigned char *)&bs_t1[5] * 3; }
API int bs_r2(void) { return *(const volatile unsigned char *)&bs_t2[5] * 4; }
API void bs_make(void *at) { new (at) Slots; }
#ifdef EDIT
API int bs_c0(Slots *p, unsigned i) { return p->Slots::two(i) + 1000; }
API int bs_c1(Slots *p, unsigned i) { return p->Slots::one(i) + 1077; }
#else
API int bs_c0(Slots *p, unsigned i) { return p->Slots::one(i) + 1000; }
API int bs_c1(Slots *p, unsigned i) { return p->Slots::two(i) + 1077; }
#endif
API int bs_c2(Slots *p, unsigned i) { return p->Slots::three(i) + 1077; }
