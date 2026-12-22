// A constant folded into the address of a variable copied from another
// module, in a program with a fixed base: whatever number the sum is, the
// code names the variable. AT and BYTES (build.sh) are where the linker puts
// e_table and e_bytes, so that the sums below are the numbers in the names.
struct record { int a, b; char name[24]; };
extern int e_table[64];
extern char e_bytes[64];
extern struct record e_records[6];
extern int (*e_calls[4])(int);
#define FN __attribute__((noinline, noclone))
#define TABLE(sum) e_table[c - ((AT) - (sum)) / 4]
#define BYTE(sum) e_bytes[c - ((BYTES) - (sum))]

FN int f_negative(long c) { return e_table[c - 2000000]; }
FN int f_0xc620(long c) { return TABLE(0xc620); }
FN int f_0x100(long c) { return TABLE(0x100); }
FN int f_0x10(long c) { return TABLE(0x10); }
FN int f_0(long c) { return TABLE(0); }
FN int f_minus_0x10(long c) { return TABLE(-0x10); }
FN int *f_0_taken(long c) { return &TABLE(0); }
FN int *f_0x40_taken(long c) { return &TABLE(0x40); }
// Next to a register alone, as a field of a structure is.
FN int f_field_0x90(long c) { return BYTE(0x90); }
FN int f_field_0x10(long c) { return BYTE(0x10); }
FN int f_field_minus_0x90(long c) { return BYTE(-0x90); }
FN void f_store(long c, int v) { e_table[c - 3000000] = v; }
FN int *f_taken(long c) { return &e_table[c - 3000000]; }
FN int f_call(long c, int x) { return e_calls[c - 600000](x) + 1; }
// Added to a register, and compared with one, as an immediate.
FN char *f_added(long c) { return &e_records[c - 300000].name[3]; }
FN int f_compared(long x) { return x == (long)e_table - 0x8000000; }

// None of the variables: small and negative numbers, fields of a structure,
// and the function's own frame.
struct fields { long first, next[8]; };
FN int k_small(struct fields *p, int c) { p->next[7] = 0; p->next[3] = -1; p->next[2] = 300; return c * 77 + 0x123; }
FN long k_minus_one(struct fields *p) { return p->next[4] > 5 ? -1 : p->first + 90; }
FN int k_scaled(int c) { return c == 1000 ? 5 : -22; }
FN int k_frame(int c) {
  volatile int local[200];
  local[c & 127] = c;
  local[150] = 1;
  return local[c & 63] + local[150];
}
FN int k_frame_pointer(int c, long n) {
  volatile int local[200];
  volatile char sized[n];
  local[c & 127] = c;
  local[150] = 1;
  sized[n - 1] = 2;
  return local[c & 63] + local[150] + sized[0];
}

void _start(void) {
  for (;;) {
    f_negative(0); f_0xc620(0); f_0x100(0); f_0x10(0); f_0(0); f_minus_0x10(0); f_0_taken(0); f_0x40_taken(0);
    f_field_0x90(0); f_field_0x10(0); f_field_minus_0x90(0); f_store(0, 0); f_taken(0); f_call(0, 0);
    f_added(0); f_compared(0); k_small(0, 0); k_minus_one(0); k_scaled(0); k_frame(0); k_frame_pointer(0, 1);
  }
}
