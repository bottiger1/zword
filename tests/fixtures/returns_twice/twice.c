/* Variables changed between the two returns of setjmp, in stripped images that
   hold setjmp's code and no name for it (build.sh). */
#include <setjmp.h>
#ifdef _MSC_VER
#define NOINLINE __declspec(noinline)
#define sigjmp_buf jmp_buf
#define sigsetjmp(buf, mask) setjmp(buf)
#else
#define NOINLINE __attribute__((noinline))
#endif

typedef void (*jump_fn)(void *);
jmp_buf place;
sigjmp_buf masked;
volatile int sink;
void *volatile saved[16];

/* The buffer is a global: no address of the frame is used. */
NOINLINE int with_global(int a, jump_fn may_jump) {
    volatile int v = a * 3;
    if (setjmp(place))
        return v;
    v = a * 5;
    may_jump(place);
    return 0;
}

NOINLINE int with_local(int a, jump_fn may_jump) {
    jmp_buf here;
    volatile int v = a * 7;
    if (setjmp(here))
        return v;
    v = a * 9;
    may_jump(here);
    return 0;
}

NOINLINE int with_mask(int a, jump_fn may_jump) {
    volatile int v = a * 11;
    if (sigsetjmp(masked, 1))
        return v;
    v = a * 13;
    may_jump(masked);
    return 0;
}

/* The same with a function that returns once. */
NOINLINE int keeps(void *volatile *to) {
    to[0] = to[1];
    to[2] = (void *)to;
    return 0;
}
NOINLINE int with_other(int a, jump_fn may_jump) {
    volatile int v = a * 15;
    if (keeps(saved))
        return v;
    v = a * 17;
    may_jump((void *)saved);
    return 0;
}

int main(int n, char **arguments) {
    jump_fn may_jump = (jump_fn)(void *)arguments;
    sink = with_global(n, may_jump) + with_local(n, may_jump) + with_mask(n, may_jump) +
           with_other(n, may_jump);
    return sink;
}
#ifdef BARE
/* What sigsetjmp calls, so that no more of the C library is linked. */
int __sigprocmask(int how, const void *set, void *old) {
    sink = how;
    return set == old;
}
void _start(void) {
    main(1, 0);
    for (;;)
        ;
}
#endif
