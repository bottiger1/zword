/* unit_init_pe.cpp: one of eight units built from this file (UNIT names
   it), each with a unit-local object of one name that the unit's dynamic
   initializer builds through an out-of-line constructor. Unit 0 defines
   the constructor and a table of FILL initialised words, so the objects
   start in the zeros the file holds past the table and run on past the
   section's file bytes. PAD=1 gives unit 3 a zeroed array before its
   object, so the objects after it move; EDIT=1 changes unit 5's
   argument. */
struct Reg {
    int v;
    Reg(int);
};
#if UNIT == 0
long ui_sink;
long ui_table[FILL] = {1};
__declspec(noinline) Reg::Reg(int x) : v(x) { ui_sink += x; }
#endif
#if PAD && UNIT == 3
static long ui_pad[64];
long ui_touch(int k) { return ui_pad[k & 63]++; }
#endif
#if EDIT && UNIT == 5
static Reg reg(999);
#else
static Reg reg(UNIT * 3 + 1);
#endif
