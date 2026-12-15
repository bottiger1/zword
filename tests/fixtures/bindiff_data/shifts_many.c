/* Many distinct shifts between two builds: a member added to a structure
   (offsets past it move by 8), a slot added to a table of functions
   (later slots move by 8), seventy constants each changed by its own
   amount, and 32-bit constants that cross zero. Build with -DEDIT_new for
   the new build. */
#define N __attribute__((noinline, noipa))
#ifdef EDIT_new
#define ADDED long added;
#define SLOT long (*fx)(void *);
#define BY(i) ((i) + 1)
#define Z 8
#else
#define ADDED
#define SLOT
#define BY(i) 0
#define Z (-8)
#endif
struct S { long a; long b; ADDED long c; long d; long e; int f; int g; };
#define M(i, field) N long m_##i(struct S *s) { return s->field * (i + 3) + s->a; }
M(0, c)
M(1, d)
M(2, e)
M(3, f)
M(4, g)
M(5, c)
M(6, d)
M(7, e)
M(8, f)
M(9, g)
M(10, c)
M(11, d)
struct T { long (*f0)(void *); long (*f1)(void *); SLOT long (*f2)(void *); long (*f3)(void *); long (*f4)(void *); };
#define V(i, slot) N long v_##i(struct T **o) { return (*o)->slot((void *)o) + i; }
V(0, f2)
V(1, f3)
V(2, f4)
V(3, f2)
V(4, f3)
V(5, f4)
#define K(i) N long k_##i(void) { return 1000 + i * 7 + BY(i); }
K(0) K(1) K(2) K(3) K(4) K(5) K(6) K(7) K(8) K(9)
K(10) K(11) K(12) K(13) K(14) K(15) K(16) K(17) K(18) K(19)
K(20) K(21) K(22) K(23) K(24) K(25) K(26) K(27) K(28) K(29)
K(30) K(31) K(32) K(33) K(34) K(35) K(36) K(37) K(38) K(39)
K(40) K(41) K(42) K(43) K(44) K(45) K(46) K(47) K(48) K(49)
K(50) K(51) K(52) K(53) K(54) K(55) K(56) K(57) K(58) K(59)
K(60) K(61) K(62) K(63) K(64) K(65) K(66) K(67) K(68) K(69)
N int z_a(void) { return Z; }
N int z_b(int x) { return x + Z - 100; }
