// The variable imp_two.c copies, at two versions.
int one[16] = {1}, two[16] = {2};
__asm__(".symver one,vers@V1\n.symver two,vers@@V2");
