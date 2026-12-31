// The low byte, the second byte or the low word of a register that holds the
// address of an object is written, or the address is aligned or tagged.
typedef unsigned long long Word;

#ifdef _MSC_VER
#define EX extern "C" __declspec(dllexport)
#define NI __declspec(noinline)
#else
#define EX extern "C" __attribute__((visibility("default")))
#define NI __attribute__((noinline))
#endif

struct Entry {
    int value;
    int other;
    Entry *next;
};

static Entry entries[16];
static char letters[256];
static char marks[4];
static char flags[4];
static void *held;
static Word word;

EX void fill(int k) {
    for (int i = 0; i < 16; i++) {
        entries[i].value = k - i;
        entries[i].next = i % 3 ? &entries[(i + k) & 15] : 0;
    }
    for (int i = 0; i < 256; i++) letters[i] = (char)(i * k);
    marks[k & 3] = (char)k;
    flags[k & 3] = (char)(k + 1);
}

EX void *last_held(void) { return held; }

EX Word last_word(void) { return word; }

NI int taken(Word a) {
    word = a;
    return (int)(a >> 3);
}

// g++ -Os computes the element's address in RAX and writes AL.
EX unsigned char byte_of(int k) {
    Entry *p = entries[k & 15].next;
    return (unsigned char)(p ? p->value : 0x141);
}

EX unsigned short word_of(int k) {
    Entry *p = entries[k & 15].next;
    return (unsigned short)(p ? p->value : 0x1412);
}

// The register was stored before its low byte is written.
EX unsigned char byte_after(void) {
    held = letters;
    return 0x7f;
}

// The whole register is read after the write of its low byte or word.
EX int byte_passed(void) { return taken(((Word)entries & ~(Word)0xff) | 0x41); }

EX void word_stored(void) { word = ((Word)entries & ~(Word)0xffff) | 0x1234; }

EX void second_stored(void) { word = ((Word)entries & ~(Word)0xff00) | 0x4100; }

EX bool byte_compared(Word a) { return a == (((Word)letters & ~(Word)0xff) | 0x41); }

// Tagged and aligned.
EX int tagged(void) { return taken((Word)&marks[1] | 4); }

EX void flipped(void) { word = (Word)&flags[1] ^ 2; }

EX int aligned(void) { return taken((Word)&letters[1] & ~(Word)63); }

// Numbers wherever the image is loaded, and an address of the object itself.
EX int in_page(void) { return (int)((Word)&letters[1] & 1) + word_of(3); }

EX int inside(void) { return taken((Word)&letters[17]); }
