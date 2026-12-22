// The variables imp_fold.c copies, built with no versions, with V1 and with V2.
struct record { int a, b; char name[24]; };
int e_table[64] = {1, 2, 3};
char e_bytes[64] = {4, 5};
struct record e_records[6] = {{1, 2}};
static int one(int x) { return x + 1; }
int (*e_calls[4])(int) = {one, one, one, one};
