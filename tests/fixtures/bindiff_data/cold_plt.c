/* cold_plt.c: cold_switch.c's switch, with a cold function before it in
   .text.unlikely, sized so that cs_pick.cold starts where the bytes of a
   lazy .plt entry (push $0) could name it as an operand relative to the
   instruction. Only cs_pick's table enters the part. EDIT=2 changes only
   the code of the rare case. */
#ifndef EDIT
#define EDIT 1
#endif
#ifndef TEN
#define TEN 0
#endif
#ifndef SEVEN
#define SEVEN 0
#endif
__attribute__((cold, noinline)) void cs_rare(int);
extern int cs_g, cs_h;

__attribute__((cold)) void cs_fill(void)
{
#define T(n) if (TEN > n) cs_rare(n + 1);
    T(0) T(1) T(2) T(3) T(4) T(5) T(6) T(7) T(8) T(9) T(10) T(11)
#define S(n) if (SEVEN > n) cs_rare(0);
    S(0) S(1) S(2) S(3) S(4) S(5) S(6) S(7) S(8) S(9)
}

int cs_pick(int x)
{
    switch (x) {
    case 0: return cs_g + 1;
    case 1: return cs_g * 3 + cs_h;
#if EDIT == 2
    case 2: cs_rare(42); return 7;
#else
    case 2: cs_rare(2); return 7;
#endif
    case 3: return cs_g - 5;
    case 4: return cs_g ^ 9;
    case 5: return cs_g << 2;
    default: return cs_h + x;
    }
}
