/* Builds of a library whose text is proven whole in one build and not in
 * the other. Each text lies alone in a section of its own in the base
 * build, where the section's end ends its zeros; in the edit a float that
 * code reads follows it in that section, and nothing proves where the
 * text ends. No text changes, and no code.
 *   EDIT_base: the base build.
 *   EDIT_next: tp_scale's and tp_twice's floats follow the texts (volatile,
 *              so that the compiler reads them where they lie). */
#define EXPORT __attribute__((noinline))
__attribute__((section(".tp_one"))) static const char tp_text[] = "tp text";
__attribute__((section(".tp_two"))) static const char tp_other[] = "tp other";
#ifdef EDIT_next
__attribute__((section(".tp_one"))) static const volatile float tp_k = 1.5f;
__attribute__((section(".tp_two"))) static const volatile float tp_m = 2.5f;
#else
static const volatile float tp_k = 1.5f;
static const volatile float tp_m = 2.5f;
#endif
static const char *const tp_table[] = {tp_other};

EXPORT const char *tp_name(void) { return tp_text; }
EXPORT const char *const *tp_pick(void) { return tp_table; }
EXPORT float tp_scale(float x) { return x * tp_k; }
EXPORT float tp_twice(float x) { return x * tp_m; }
