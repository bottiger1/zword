/* `edit` moves bv_w0, bv_w6 and the twin bv_f1 from the counter bv_n0 to bv_n2; bv_w3 goes on reading bv_n0. Nothing
 * else changes. The twins bv_f0 to bv_f2 read tables that differ past the entries a stripped build shows of them. */
#define INNER __attribute__((noinline,noclone)) static
#define DATA static __attribute__((used))
DATA const unsigned char bv_t0[16]={170,210,21,169,162,153,136,193,204,154,188,193,133,176,128,166};
DATA const unsigned char bv_t1[16]={170,210,164,169,162,153,136,193,204,154,188,97,133,176,128,166};
DATA const unsigned char bv_t2[16]={170,210,164,169,162,153,136,193,204,154,188,193,133,176,2,166};
DATA const unsigned char bv_t3[16]={170,210,164,169,162,153,136,193,204,154,188,193,133,176,128,166};
DATA const unsigned char bv_t4[16]={170,210,164,169,162,153,136,193,204,7,188,193,133,176,128,166};
DATA int bv_n0=41; DATA int bv_p0[600]={1,2};
DATA int bv_n1=40; DATA int bv_p1[600]={1,2};
DATA int bv_n2=41; DATA int bv_p2[600]={1,2};
#ifdef EDIT
#define V bv_n2
#else
#define V bv_n0
#endif
INNER int bv_f0(unsigned i){return bv_t4[i&15]*3+bv_t4[(i>>4)&15]+bv_n2;}
INNER int bv_f1(unsigned i){return bv_t2[i&15]*3+bv_t2[(i>>4)&15]+V;}
INNER int bv_f2(unsigned i){return bv_t0[i&15]*3+bv_t0[(i>>4)&15]+bv_n1;}
int bv_c0(unsigned i){return bv_f0(i)-1000;}
int bv_c1(unsigned i){return bv_f1(i)*1077;}
int bv_c2(unsigned i){return bv_f2(i)+1154;}
int bv_r0(void){return *(const volatile unsigned char*)&bv_t0[8]*2;}
int bv_r3(void){return *(const volatile unsigned char*)&bv_t3[8]*5;}
int bv_r4(void){return *(const volatile unsigned char*)&bv_t4[8]*6;}
int bv_w0(void){return V++;}
int bv_w1(void){return bv_n1--;}
int bv_w2(void){return bv_n2+=3;}
int bv_w3(void){return bv_n0*2;}
int bv_w4(void){return bv_n1^=5;}
int bv_w5(void){return bv_n2+=9;}
int bv_w6(void){return V*7;}
