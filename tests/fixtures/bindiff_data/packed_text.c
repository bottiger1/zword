/* Builds of a program without base relocations (an MSVC /FIXED
 * executable, a gcc -no-pie one) whose read-only packed structure holds
 * two characters and then a pointer whose low byte is zero: the bytes at
 * the structure read as text and a NUL. pt_get takes its address.
 *   EDIT_base: the base build.
 *   EDIT_next: the pointer points 0x100 further on, which changes only
 *              the byte after the NUL. */
#ifdef _MSC_VER
#define EXPORT __declspec(dllexport) __declspec(noinline)
__declspec(align(256)) const char pt_big[1024] = "q";
#pragma pack(push, 1)
struct PT { char c[2]; const char *p; };
#pragma pack(pop)
#else
#define EXPORT __attribute__((noinline))
__attribute__((aligned(256))) const char pt_big[1024] = "q";
struct __attribute__((packed)) PT { char c[2]; const char *p; };
#endif
#ifdef EDIT_next
static const struct PT pt_packed = {{'a', 'b'}, pt_big + 0x100};
#else
static const struct PT pt_packed = {{'a', 'b'}, pt_big};
#endif
EXPORT const void *pt_get(void) { return pt_packed.c; }
int main(void) { return (int)(long long)pt_get(); }
