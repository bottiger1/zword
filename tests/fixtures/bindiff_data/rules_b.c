/* rules_b.c: where the linker set "rules" of rules_a.c ends. */
struct rule { short key; short flags; int val; };
extern const struct rule __stop_rules[] __attribute__((visibility("hidden")));
const struct rule *rules_end(void) { return __stop_rules; }
