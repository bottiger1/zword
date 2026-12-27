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
