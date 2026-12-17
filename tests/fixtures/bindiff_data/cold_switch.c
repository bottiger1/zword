/* cold_switch.c: a switch whose rare case gcc -O2 moves to a part of its
   own (cs_pick.cold, in .text.unlikely). cs_pick keeps no frame, so the
   part's unwind row starts a frame of its own, and only the switch's
   table enters the part, at its start. EDIT=2 changes only the code of
   the rare case. */
#ifndef EDIT
#define EDIT 1
#endif
__attribute__((cold, noinline)) void cs_rare(int);
extern int cs_g, cs_h;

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
