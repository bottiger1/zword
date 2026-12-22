/* Another unit with statics of the names of bare_move.c, so that the names place nothing. */
#define DATA static __attribute__((used))
DATA int bv_n0=1; DATA int bv_n1=2; DATA int bv_n2=3; DATA int bv_p0[3]={7}; DATA int bv_p1[3]={8}; DATA int bv_p2[3]={9};
DATA const unsigned char bv_t0[3]={1,2}; DATA const unsigned char bv_t1[3]={2,2}; DATA const unsigned char bv_t2[3]={3,4}; DATA const unsigned char bv_t3[3]={8,4}; DATA const unsigned char bv_t4[3]={5,6};
__attribute__((used,noinline)) static int bv_f0(int x){return x*91;}
__attribute__((used,noinline)) static int bv_f1(int x){return x*92+3;}
__attribute__((used,noinline)) static int bv_f2(int x){return x^92;}
