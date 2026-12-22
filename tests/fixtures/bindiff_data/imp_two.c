// A program that copies both versions of one variable; EDIT exchanges them.
extern int first[16], second[16];
#ifdef EDIT
__asm__(".symver first,vers@V2\n.symver second,vers@V1");
#else
__asm__(".symver first,vers@V1\n.symver second,vers@V2");
#endif
#define FN __attribute__((noinline, noclone))
FN int t_far(long c) { return first[c - 2000000]; }
FN int t_near(void) { return first[3]; }
FN int t_other(long c) { return second[c - 2000000]; }
FN int k_none(int c) { return c * 77 + 0x123; }
void _start(void) { for (;;) { t_far(0); t_near(); t_other(0); k_none(0); } }
