#include <stdio.h>
int lib_rnd(int);
int main(int argc, char **argv) { printf("%d\n", lib_rnd(argc) + lib_rnd(argc + 1)); return 0; }
