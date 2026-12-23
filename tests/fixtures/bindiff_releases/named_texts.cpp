// A library in two releases that differ in their texts.
#define LATER (LEVEL - 1)
#if LEVEL > 1
#define CHANGED(old, later) later
#else
#define CHANGED(old, later) old
#endif
#ifdef _MSC_VER
#define DATA extern "C" __declspec(dllexport)
#define CODE extern "C" __declspec(dllexport)
#define ALIGNED __declspec(align(64))
extern "C" {
__declspec(noinline) void show(const char *text) {
    static const char *volatile shown;
    shown = text;
}
__declspec(noinline) void number(int x) { static volatile int kept; kept = x; }
}
#else
#define DATA extern "C" __attribute__((visibility("hidden")))
#define CODE extern "C"
#define ALIGNED alignas(64)
extern "C" {
void show(const char *);
void number(int);
}
#endif

// None begins where another ends.
DATA ALIGNED const char greeting[] = CHANGED("old message", "new message");
DATA ALIGNED const char entries[] = CHANGED("abc\0def", "abc\0deg");
DATA ALIGNED const char kept[] = "the same";

// The text with a name is all that changed, or a number too.
CODE void greet() { show(greeting); }
CODE void greet_more() { number(LATER); show(greeting); }
CODE const char *all_entries() { number(LATER); return entries; }
// These use none that changed.
CODE void show_kept() { number(LATER); show(kept); }
CODE void count() { number(LATER); }
// A text without a name.
CODE void show_other() { show(CHANGED("one text", "other text")); }
