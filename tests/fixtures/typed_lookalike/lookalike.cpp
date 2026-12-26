// Functions of the image itself that only have the name of a library's, and
// two of variable arguments, called with an integer or a pointer that is the
// low half of an XMM register.
#include <emmintrin.h>
#include <stdarg.h>

#ifdef _MSC_VER
#define SHOWN extern "C" __declspec(dllexport)
#define OWN extern "C" __declspec(noinline)
#define OWN_MEMORY OWN __declspec(restrict)
#define CALLED __cdecl
typedef unsigned long long Size;
#else
#define SHOWN extern "C" __attribute__((visibility("default")))
#define OWN extern "C" __attribute__((visibility("default"), noinline, noclone))
#define OWN_MEMORY OWN
#define CALLED
typedef unsigned long Size;
#endif

struct Pair {
    void *first;
    void *second;
    long long third;
    long long fourth;
    __m128i whole;
    __m128i other;
};

struct File;

extern "C" {
unsigned long long seen = 5381;
}

static void mix(unsigned long long value) { seen = (seen * 33) ^ value; }

OWN void CALLED free(void *memory) { mix((Size)memory); }
OWN long long CALLED _lseeki64(int file, long long offset, int origin) {
    mix(offset + file * 3 + origin);
    return (long long)seen;
}
OWN int CALLED puts(const char *text) {
    mix((Size)text);
    return (int)seen;
}
OWN_MEMORY void *CALLED realloc(void *memory, Size size) {
    mix((Size)memory);
    mix(size);
    return memory;
}
OWN Size CALLED fread(void *buffer, Size size, Size count, File *file) {
    mix((Size)buffer);
    mix(size);
    mix(count);
    mix((Size)file);
    return size ^ 3;
}
OWN int CALLED printf(const char *format, ...) {
    va_list list;
    va_start(list, format);
    mix((Size)format);
    for (; *format; format++)
        if (*format == 'd')
            mix(va_arg(list, int));
    va_end(list);
    return (int)seen;
}
OWN int CALLED snprintf(char *buffer, Size size, const char *format, ...) {
    va_list list;
    va_start(list, format);
    mix((Size)buffer);
    mix(size);
    for (; *format; format++)
        if (*format == 'd')
            mix(va_arg(list, int));
    va_end(list);
    return (int)seen;
}

// The register is stored whole, so it stays one of 16 bytes.
static __inline __m128i chosen(Pair *pair, int kind) {
    __m128i value = _mm_loadu_si128((__m128i *)&pair->third);
    if (kind > 1)
        value = pair->other;
    pair->whole = value;
    return value;
}

SHOWN int memory_given_back(Pair *pair, int kind) {
    free((void *)_mm_cvtsi128_si64(chosen(pair, kind)));
    return kind;
}
SHOWN int offset_sought(Pair *pair, int kind) {
    return (int)_lseeki64(kind, _mm_cvtsi128_si64(chosen(pair, kind)), 2);
}
SHOWN int text_shown(Pair *pair, int kind) {
    return puts((const char *)_mm_cvtsi128_si64(chosen(pair, kind)));
}
SHOWN int memory_grown(Pair *pair, int kind) {
    return (int)(long long)realloc(pair->first, _mm_cvtsi128_si64(chosen(pair, kind)));
}
SHOWN int size_read(Pair *pair, int kind) {
    return (int)fread(pair->first, _mm_cvtsi128_si64(chosen(pair, kind)), 1, 0);
}
SHOWN int format_chosen(Pair *pair, int kind) {
    return printf((const char *)_mm_cvtsi128_si64(chosen(pair, kind)), kind);
}
SHOWN int size_of_buffer(Pair *pair, int kind) {
    return snprintf((char *)pair->first, (Size)_mm_cvtsi128_si64(chosen(pair, kind)), "%d", kind);
}
SHOWN int buffer_written(Pair *pair, int kind) {
    return snprintf((char *)_mm_cvtsi128_si64(chosen(pair, kind)), 16, "%d", kind);
}
SHOWN int integer_printed(Pair *pair, int kind) {
    return snprintf((char *)pair->first, 16, "%lld", _mm_cvtsi128_si64(chosen(pair, kind)));
}
