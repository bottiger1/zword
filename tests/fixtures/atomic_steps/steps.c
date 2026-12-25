/* Atomic updates of one object at a fixed address and of one behind a
   pointer, with no use of a result, of the old value, of the new one and of
   the flags. Built with cl and with gcc by build.sh; nothing here is ever run. */
#ifdef _MSC_VER
#include <intrin.h>
#define API __declspec(dllexport)
typedef long word;
typedef __int64 wide;
#define INC(p) _InterlockedIncrement(p)
#define DEC(p) _InterlockedDecrement(p)
#define ADD(p, n) _InterlockedExchangeAdd(p, n)
#define AND(p, n) _InterlockedAnd(p, n)
#define OR(p, n) _InterlockedOr(p, n)
#define XOR(p, n) _InterlockedXor(p, n)
#define SWAP(p, n) _InterlockedExchange(p, n)
#define CAS(p, old, n) _InterlockedCompareExchange(p, n, old)
#define INC2(p) _InterlockedIncrement16(p)
#define DEC2(p) _InterlockedDecrement16(p)
#define OR1(p, n) _InterlockedOr8(p, n)
#define AND2(p, n) _InterlockedAnd16(p, n)
#define INC8(p) _InterlockedIncrement64(p)
#define DEC8(p) _InterlockedDecrement64(p)
#define ADD8(p, n) _InterlockedExchangeAdd64(p, n)
#define SET(p, bit) _interlockedbittestandset(p, bit)
#define CLEAR(p, bit) _interlockedbittestandreset(p, bit)
#define FLIP(p, bit) (_InterlockedXor(p, 1 << (bit)) >> (bit) & 1)
#else
#define API __attribute__((visibility("default")))
typedef int word;
typedef long wide;
#define INC(p) __atomic_add_fetch(p, 1, __ATOMIC_SEQ_CST)
#define DEC(p) __atomic_sub_fetch(p, 1, __ATOMIC_SEQ_CST)
#define ADD(p, n) __atomic_fetch_add(p, n, __ATOMIC_SEQ_CST)
#define AND(p, n) __atomic_fetch_and(p, n, __ATOMIC_SEQ_CST)
#define OR(p, n) __atomic_fetch_or(p, n, __ATOMIC_SEQ_CST)
#define XOR(p, n) __atomic_fetch_xor(p, n, __ATOMIC_SEQ_CST)
#define SWAP(p, n) __atomic_exchange_n(p, n, __ATOMIC_SEQ_CST)
#define CAS(p, old, n) __sync_val_compare_and_swap(p, old, n)
#define INC2(p) INC(p)
#define DEC2(p) DEC(p)
#define OR1(p, n) OR(p, n)
#define AND2(p, n) AND(p, n)
#define INC8(p) INC(p)
#define DEC8(p) DEC(p)
#define ADD8(p, n) ADD(p, n)
#define SET(p, bit) (OR(p, 1 << (bit)) >> (bit) & 1)
#define CLEAR(p, bit) (AND(p, ~(1 << (bit))) >> (bit) & 1)
#define FLIP(p, bit) (XOR(p, 1 << (bit)) >> (bit) & 1)
#endif

struct Counts {
    int kind;
    word users;
    short parts;
    char flags;
    wide total;
};
static struct Counts counts, rows[8];
API word of_another;

#define EACH(name, params, users, parts, flags, total)                                             \
    API void name##_inc params { INC(users); }                                                     \
    API void name##_dec params { DEC(users); }                                                     \
    API void name##_add params { ADD(users, n); }                                                  \
    API void name##_add_five params { ADD(users, 5); }                                             \
    API void name##_sub params { ADD(users, -n); }                                                 \
    API void name##_and params { AND(users, n); }                                                  \
    API void name##_or params { OR(users, n); }                                                    \
    API void name##_xor params { XOR(users, n); }                                                  \
    API void name##_swap params { SWAP(users, n); }                                                \
    API void name##_swap_zero params { SWAP(users, 0); }                                           \
    API void name##_cas params { CAS(users, n, 9); }                                               \
    API void name##_inc2 params { INC2(parts); }                                                   \
    API void name##_dec2 params { DEC2(parts); }                                                   \
    API void name##_or1 params { OR1(flags, (char)n); }                                            \
    API void name##_and2 params { AND2(parts, (short)n); }                                         \
    API void name##_inc8 params { INC8(total); }                                                   \
    API void name##_dec8 params { DEC8(total); }                                                   \
    API void name##_add8 params { ADD8(total, n); }                                                \
    API int name##_new_inc params { return INC(users); }                                           \
    API int name##_new_dec params { return DEC(users); }                                           \
    API int name##_old_add params { return ADD(users, n); }                                        \
    API int name##_new_add params { return ADD(users, n) + n; }                                    \
    API int name##_old_inc params { return ADD(users, 1); }                                        \
    API int name##_old_swap params { return SWAP(users, n); }                                      \
    API int name##_old_cas params { return CAS(users, n, 9); }                                     \
    API int name##_old_or params { return OR(users, n); }                                          \
    API int name##_new_and params { return AND(users, n) & n; }                                    \
    API int name##_last params { return DEC(users) == 0; }                                         \
    API int name##_first params { return INC(users) == 1; }                                        \
    API int name##_below params { return DEC(users) < 0 ? 3 : n; }                                 \
    API wide name##_new_inc8 params { return INC8(total); }                                        \
    API void name##_not params { XOR(users, -1); }                                                 \
    API int name##_set params { return SET(users, 5) ? n : 3; }                                    \
    API int name##_clear params { return CLEAR(users, 5) ? n : 3; }                                \
    API int name##_flip params { return FLIP(users, 5) ? n : 3; }                                  \
    API int name##_set_at params { return SET(users, n & 31) ? n : 3; }                            \
    API int name##_again params { ADD(users, n); return *(volatile word *)users; }                 \
    API void name##_from params { SWAP(users, of_another + 1); }                                   \
    API int name##_twice params { INC(users); return INC(users); }

EACH(fixed, (int n), &counts.users, &counts.parts, &counts.flags, &counts.total)
EACH(indexed, (int n, wide at), &rows[at].users, &rows[at].parts, &rows[at].flags, &rows[at].total)
EACH(through, (struct Counts *of, int n), &of->users, &of->parts, &of->flags, &of->total)

/* An object of the frame that a call may have handed to another thread. */
API void (*give)(word *);
API int local_new(int n) {
    word count = n;
    give(&count);
    INC(&count);
    give(&count);
    return ADD(&count, n) + n;
}
