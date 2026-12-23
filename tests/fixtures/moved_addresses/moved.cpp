// Computations on addresses of the image's own data whose result is not an
// address at a fixed distance: aligned, tagged, cut and compared.
#ifdef _MSC_VER
#define API extern "C" __declspec(dllexport) __declspec(noinline)
#define HERE
#else
#define API extern "C" __attribute__((visibility("default"), noinline))
#define HERE __attribute__((visibility("hidden")))
#endif

typedef unsigned long long u64;

extern "C" {
HERE extern unsigned char bytes[0x24000];
HERE extern u64 words[0x100];
#ifdef _MSC_VER
__declspec(align(16)) unsigned char bytes[0x24000];
__declspec(align(16)) u64 words[0x100];
#else
__attribute__((aligned(16))) unsigned char bytes[0x24000];
__attribute__((aligned(16))) u64 words[0x100];
#endif
extern volatile int device;
volatile int device = 1;
}

// Aligned beyond a page: where the image is loaded decides.
API u64 aligned(void) { return ((u64)bytes + 0xffff) & ~0xffffull; }
// Aligned within a page: the distance to the image's start is known.
API u64 aligned_in_page(void) { return ((u64)bytes + 0x3f) & ~0x3full; }
// A tag in the high bits, and in the low ones.
API u64 tagged_high(void) { return (u64)bytes | 0x8000000000000000ull; }
API u64 tagged_low(void) { return (u64)bytes | 1; }
// Parts of the number.
API u64 high_half(void) { return (u64)bytes >> 32; }
API unsigned page_number(void) { return (unsigned)((u64)bytes >> 12); }
API u64 shifted(void) { return (u64)bytes << 4; }
API u64 inverted(void) { return ~(u64)bytes; }
API u64 hashed(u64 x) { return x ^ (u64)words * 3; }
// The place in the page moves with no loader.
API u64 in_page(void) { return (u64)words & 0xff0; }
// Compared with a number, which only the loaded address decides, and with
// another address of the image, which it does not.
API int above(void) { return (u64)bytes > 0x100000000ull; }
API u64 distance(void) { return (u64)&bytes[0x900] - (u64)&bytes[0x100]; }

// The address of a function no table of a stripped image names.
static int triple(int x) { return x * 3; }
API void hook(int (**slot)(int)) { *slot = triple; }

// A device's register read before a call: it is no argument of it.
API int taken(int a, int b) { return a * 7 ^ b; }
API int read_then_call(int x) { (void)device; return taken(x, 5) + 1; }

#ifndef _MSC_VER
// The first byte of the image, address 0 of the file.
extern "C" HERE const unsigned char __ehdr_start[];
API const void *header(void) { return __ehdr_start; }
#endif

// The bits of an address below 0x10000 of the file are no zeros above it.
API u64 upper_bits(u64 x) { return x & (u64)triple & ~0xffffull; }
API u64 cleared_word(u64 x, u64 y) {
  u64 value = x & (u64)triple;
  *(unsigned short *)&value = (unsigned short)y;
  return value;
}
// The same behind a branch: what a join's readers need of each bit.
API u64 cleared_word_after_a_branch(u64 x, u64 y, u64 *to) {
  if (x) to[3] = 1;
  u64 value = y & (u64)triple;
  *(unsigned short *)&value = 0;
  to[2] = value;
  return x + 1;
}
