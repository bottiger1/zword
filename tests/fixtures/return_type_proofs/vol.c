/* Source-void functions whose code leaves a load in RAX for nothing. */
#include <stdint.h>
#ifdef _MSC_VER
#define EXPORT __declspec(dllexport)
#define NOINLINE __declspec(noinline)
#else
#define EXPORT __attribute__((visibility("default")))
#define NOINLINE __attribute__((noinline))
#endif

/* (void)*p of a volatile: the load stays, nothing reads it. */
EXPORT void v_touch(volatile int *p) { (void)*p; }
/* Same, 64-bit. */
EXPORT void v_touch64(volatile int64_t *p) { (void)*p; }
/* Read a status register to clear it, then write another one. */
EXPORT void v_ack(volatile uint32_t *regs) { regs[1] = 1; (void)regs[0]; }
/* The int version: the same code. */
EXPORT int i_touch(volatile int *p) { return *p; }
#ifndef _MSC_VER
/* An atomic load whose value is discarded. */
EXPORT void a_touch(int *p) { (void)__atomic_load_n(p, __ATOMIC_SEQ_CST); }
#endif
/* Callers that ignore the results, so the callers say void. */
EXPORT void use_all(volatile int *p, volatile int64_t *q, volatile uint32_t *r) {
    v_touch(p); v_touch64(q); v_ack(r); i_touch(p);
#ifndef _MSC_VER
    a_touch((int *)p);
#endif
    v_touch(p);
}
