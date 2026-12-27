// Strings of a read-only section right behind a number whose last byte is not
// 0, and numbers there that read as a few characters.
#define EXPORT extern "C" __declspec(dllexport)

extern "C" int _fltused = 0;

EXPORT const unsigned table[] = {
    0x3f800000,             // 1.0f
    0x64636261, 0x00000067, // "abcdg" to a reader of characters
    0x3f800000,
};
EXPORT float scaled(float value) { return value * 1.75f; }
EXPORT const char *label() { return "settings of a window"; }
EXPORT const unsigned *words() { return &table[1]; }

// Records whose first member is a text, behind another one's number. What
// takes one reads its number too: the address is no string of nine bytes.
struct command {
    char name[12];
    float value;
};
static const command commands[] = {
    {"distance", 1.5f}, {"settings", 2.5f}, {"textures", 0.0f}, {"rotation", 4.5f}};
__declspec(noinline) static float weigh(const command *c) { return c->value * c->name[0]; }
static const command *chosen;
EXPORT float second() { return weigh(&commands[1]) + weigh(&commands[2]); }
EXPORT const command *third() { return &commands[2]; }
EXPORT void choose() { chosen = &commands[1]; }
EXPORT const command *get() { return chosen; }
