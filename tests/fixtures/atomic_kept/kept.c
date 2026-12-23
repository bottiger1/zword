/* Every function holds a known number of atomic operations; what is stored
 * or read around them does not make one disappear. */
#ifdef _MSC_VER
#include <intrin.h>
#define X __declspec(dllexport)
typedef unsigned u32;
typedef unsigned long long u64;
#define ADD(p, v) ((u32)_InterlockedExchangeAdd((volatile long *)(p), (long)(v)))
#define SUB(p, v) ((u32)_InterlockedExchangeAdd((volatile long *)(p), -(long)(v)))
#define AND(p, v) ((u32)_InterlockedAnd((volatile long *)(p), (long)(v)))
#define OR(p, v) ((u32)_InterlockedOr((volatile long *)(p), (long)(v)))
#define XOR(p, v) ((u32)_InterlockedXor((volatile long *)(p), (long)(v)))
#define SWAP(p, v) ((u32)_InterlockedExchange((volatile long *)(p), (long)(v)))
#define CAS(p, o, v) ((u32)_InterlockedCompareExchange((volatile long *)(p), (long)(v), (long)(o)))
#define FENCE() __faststorefence()
void (*start_)(u32 *);
void (*stop_)(void);
#define start start_
#define stop stop_
X void set(void (*a)(u32 *), void (*b)(void)) { start_ = a; stop_ = b; }
#else
#define X __attribute__((visibility("default")))
typedef unsigned u32;
typedef unsigned long long u64;
#define ADD(p, v) __atomic_fetch_add((p), (v), __ATOMIC_SEQ_CST)
#define SUB(p, v) __atomic_fetch_sub((p), (v), __ATOMIC_SEQ_CST)
#define AND(p, v) __atomic_fetch_and((p), (v), __ATOMIC_SEQ_CST)
#define OR(p, v) __atomic_fetch_or((p), (v), __ATOMIC_SEQ_CST)
#define XOR(p, v) __atomic_fetch_xor((p), (v), __ATOMIC_SEQ_CST)
#define SWAP(p, v) __atomic_exchange_n((p), (v), __ATOMIC_SEQ_CST)
#define CAS(p, o, v) __sync_val_compare_and_swap((p), (o), (v))
#define FENCE() __atomic_thread_fence(__ATOMIC_SEQ_CST)
extern void start(u32 *p);
extern void stop(void);
#endif

/* A plain store of the whole word follows. */
X u32 over_add(u32 *p, u32 *q, u32 b) { u32 v = *q, y = ADD(p + 3, v) + v; p[3] = b; return y * 3; }
X u32 over_cas(u32 *p, u32 o, u32 b) { u32 y = CAS(p + 2, o, 7); p[2] = b * 5; return y ^ b; }
X u32 over_swap(u32 *p, u32 b) { u32 y = SWAP(p, 1); *p = b; return y; }
X void over_unread(u32 *p, u32 b) { AND(p, b); *p = b; }
X void over_store(u32 *p, u32 b) { SWAP(p, 1); *p = b; }
X u64 over_wide(u64 *p, u32 b) { u32 y = OR((u32 *)p, b); *p = b + 1ull; return y + 1ull; }

/* In a slot of the frame whose address went away, over a call's end. */
X u32 frame_add(u32 n) { u32 x = n; start(&x); ADD(&x, n); x = 0; stop(); return x; }
X u32 frame_swap(u32 n) { u32 x = n, y; start(&x); y = SWAP(&x, 5); x = n; stop(); return y; }
X void frame_end(u32 n) { u32 x = n; start(&x); OR(&x, n); x = 0; stop(); }

/* The store before an operation is seen before it. */
X void around(u32 *p, u32 *q, u32 b) { p[0] = 1; ADD(q, b); p[0] = 2; }
X void around_fence(u32 *p) { p[0] = 1; FENCE(); p[0] = 2; }

/* The operation's own old value, not one read before it. */
X u32 wake(u32 *p) { u32 s = *(volatile u32 *)p; u32 o = SWAP(p, (s + 4) & ~3u); return o & 2 ? o : 0; }
X u32 take(u32 *p) { return *(volatile u32 *)p == 0 && SWAP(p, 1) == 0; }

/* The result compared at another width; operands the operation shares. */
struct object { void (**table)(struct object *); u32 count; };
X void drop(struct object *o) { if (ADD(&o->count, -1) == 1) o->table[1](o); }
X u32 split_add(u32 *p, u32 n) { return ADD(p, n + 5); }
X u32 split_sub(u32 *p, u32 n, u32 m) { return SUB(p, n - m); }

/* Operands a compiler may write in another way. */
X u32 all_ones(u32 *p) { return XOR(p, 0xffffffffu); }
X void low_byte(u32 *p) { AND(p, 0xffu); }
X void high_half(u32 *p) { AND(p, 0xffff0000u); }
X void set_high(u32 *p) { OR(p, 0xff000000u); }
X u32 cleared(u32 *p) { return AND(p, 0); }
X u32 nothing(u32 *p) { return OR(p, 0); }
X u32 test_set(u32 *p) { return (OR(p, 0x400) & 0x400) != 0; }
X u32 test_set_at(u32 *p, u32 n) { return (OR(p, 1u << (n & 31)) & 1u << (n & 31)) != 0; }
X u32 test_reset(u32 *p) { return (AND(p, ~0x400u) & 0x400) != 0; }
X u32 test_flip(u32 *p, u32 n) { return (XOR(p, 1u << (n & 31)) & 1u << (n & 31)) != 0; }
X u32 cas_zero(u32 *p) { return CAS(p, 1, 0); }
X u32 cas_bool(u32 *p, u32 n) { return CAS(p, n, n + 1) == n; }

/* Beside plain stores of the same value. */
X void zeros(u32 *p) { p[2] = 0; SWAP(p + 1, 0); p[0] = 0; }
X void same(u32 *p, u32 b) { p[2] = b; SWAP(p + 1, b); p[0] = b; }

/* A volatile object written back as it was; no atomic operation. */
X u32 again(u32 n) { volatile u32 x = n; start((u32 *)&x); x = x; stop(); return x; }
