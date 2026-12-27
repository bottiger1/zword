// Constants given to members of unions, and to names other things have. Synthetic names only.
#ifdef _MSC_VER
extern "C" int _fltused=0;
#define EX extern "C" __declspec(dllexport)
#define NI __declspec(noinline)
#else
#define EX extern "C" __attribute__((visibility("default")))
#define NI __attribute__((noinline,noipa))
#endif
enum Lev{LEV_LOW,LEV_MID=5};enum Nm{i=1,j=2,count=3,index=4,len=5,result=6,n=7,sum=8,ptr=9,size=10,k=11,total=12,this_=13,m_=14,value=15,frame=16,flags=17,idx=18,out=19,ret=20,offset=21,end=22,cur=23,next=24,it=25,x=26,y=27,z=28};
struct U1{int a;union{Lev l[2];int i0;}u;Lev t;};struct U2{int a;union{float f[3];int i0;}u;float g;};struct U3{union{Lev l;}u;union{float f;}v;int c;};
struct E{int q;Nm a;Nm b;float f;int arr[8];E*nx;};
struct R{int&r;float f;Lev l;};struct Vb{volatile Lev l;volatile float f;volatile int c;volatile bool b;};
struct Dup{int a;};struct Dv:Dup{Lev l;float f;};struct Mi:Dup{Dv d;Lev l;float f;};
struct Big{Lev l[6];float f[6];bool b[4];};union Tu{float f;Lev l;int c;};struct Tw{Tu t;Lev l;float g;};
struct Fn{int(*f)(int);void(E::*pm)();int E::*pd;float g;Lev l;};
struct Ua{int a;union{Lev l;float f;};int c;};struct Us{int a;union{struct{Lev l;float f;}s;long long w;}u;};struct Ub{Lev l;float f;};
NI int sink(const void*p){return *(const int*)p;}
EX int k0(U1*p){p->u.l[1]=LEV_MID;return p->a;}
EX int k1(U1*p){p->u.l[1]=LEV_MID;p->t=LEV_LOW;return p->a;}
EX int k2(U2*p){p->u.f[1]=1.0f;p->u.f[2]=1.0f;p->g=1.0f;return p->a;}
EX int k3(int a){U2 p;p.a=a;p.u.f[0]=2;p.u.f[1]=1.0f;p.u.f[2]=0.0f;p.g=3;return sink(&p);}
EX int k4(int a){U1 p;p.a=a;p.u.l[0]=LEV_MID;p.u.l[1]=LEV_MID;p.t=LEV_MID;return sink(&p);}
EX int k5(U3*p){p->u.l=LEV_MID;p->v.f=1.0f;p->c=4;return 0;}
EX int k6(E*p,int c){for(int q=0;q<c;q++){p->arr[q&7]+=q;p->a=i;p->b=j;}return p->q;}
EX int k7(E*p,int c){int s=0;for(int q=0;q<c;q++){s+=p->arr[q];}p->a=sum;p->b=n;return s;}
EX int k8(E*p,int c){int s=0;while(p){s+=p->q;p->a=next;p->b=cur;p=p->nx;}return s;}
EX int k9(E*p,int c){int s=0;for(int q=0;q<c;q++)for(int r=0;r<c;r++){s+=p->arr[(q+r)&7];p->a=j;p->b=i;p->f=1.0f;}return s;}
EX int k10(int c,int*a){E e;e.q=c;e.f=1.0f;e.a=i;e.b=count;int s=0;for(int q=0;q<c;q++)s+=a[q];return sink(&e)+s;}
EX int k11(E*p,const char*t){int l=0;while(t[l])l++;p->a=len;p->b=len;return l;}
EX int k13(Vb*p){p->l=LEV_MID;p->f=1.0f;p->c=3;p->b=true;p->l=LEV_LOW;p->l=LEV_LOW;return 0;}
EX int k14(Mi*p){p->d.l=LEV_MID;p->d.f=1.0f;p->l=LEV_LOW;p->f=0;p->a=1;p->d.a=2;return 0;}
EX int k15(Big*p,int t){p->l[t]=LEV_MID;p->l[0]=LEV_MID;p->l[1]=LEV_MID;p->f[0]=1;p->f[1]=1;p->f[2]=-1;p->b[0]=1;p->b[1]=0;p->b[2]=1;return p->l[2];}
EX int k16(Big*p){for(int q=0;q<6;q++){p->l[q]=LEV_MID;p->f[q]=1.0f;}return 0;}
EX int k17(Tw*p){p->t.f=1.0f;p->l=LEV_LOW;p->g=0;return 0;}
EX int k18(Fn*p){p->f=0;p->pm=0;p->pd=0;p->g=1.0f;p->l=LEV_LOW;return 0;}
EX int k19(int a){Tw t;t.t.c=5;t.l=LEV_MID;t.g=1.0f;return sink(&t.l)+sink(&t);}
EX int k20(E*p,int c){int s=0;for(int q=0;q<c;q++){if(p->arr[q]>s){s=p->arr[q];p->a=idx;p->b=result;}}return s;}
EX int k21(int c){int q=c;R r{q,1.0f,LEV_MID};return sink(&r)+q;}
EX int k22(Ua*p){p->l=LEV_MID;p->c=1;return p->a;}
EX int k23(Ua*p){p->f=1.0f;return p->a;}
EX int k24(Us*p){p->u.s.f=1.0f;p->u.s.l=LEV_MID;return p->a;}
EX int k25(Ub*p){p->l=LEV_MID;p->f=1.0f;return 0;}
