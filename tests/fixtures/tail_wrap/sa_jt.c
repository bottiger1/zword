/* sa_jt.c (gcc -O2): a switch whose rare cases end in a call that does
   not return, which gcc moves to sa_disp.cold; only the jump table enters
   that part, the default stays in the function. EDIT changes one rare
   case. */
__attribute__((noreturn, cold)) void sa_die(int, int);
extern int sa_work(int);
int sa_disp(int op, int x)
{
    int k = sa_work(x);
    switch (op) {
    case 0: return k + sa_work(1);
    case 1: return k * 3 + sa_work(2);
    case 2: sa_die(k, 7);
    case 3: return k ^ sa_work(5);
#ifdef EDIT
    case 4: sa_die(k, 12);
#else
    case 4: sa_die(k, 11);
#endif
    case 5: return k - sa_work(9);
    case 6: sa_die(k, 13);
    case 7: return k + sa_work(21);
    case 8: sa_die(k, 17);
    default: return k;
    }
}
