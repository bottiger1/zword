/* data_tail.c: a table in writable data that the code reads and writes,
   with another object after it. EDIT=1: { 1, 5 }; EDIT=2: its last
   element 0; EDIT=3: that zero element dropped. */
#if EDIT == 3
static int dt_table[1] = { 1 };
#elif EDIT == 2
static int dt_table[2] = { 1, 0 };
#else
static int dt_table[2] = { 1, 5 };
#endif
static int dt_after = 7;

int dt_get(int k) { return dt_table[k]; }
void dt_put(int k, int v) { dt_table[k] = v; }
int dt_next(void) { return dt_after++; }
