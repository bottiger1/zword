// sa_san.cc (clang 16 -O2 -fsanitize=function): a short cold function.
// clang 16 places it in .text.unlikely. and starts it with a jump over
// its signature bytes (76 32: "jbe" read as code); linked before sa_jt.o,
// it lies before sa_disp.cold.
extern "C" int sa_ext(int);
extern "C" __attribute__((cold)) int sa_c(int x) { return sa_ext(x) + 1; }
