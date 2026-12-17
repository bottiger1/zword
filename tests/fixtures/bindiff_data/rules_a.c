/* rules_a.c: a GNU linker set. Each rule is its own object in the section
   "rules"; rule_val walks the set from __start_rules to the end rules_end
   (rules_b.c) gives, so its code names only the set's start, where the
   first rule's symbol is one rule's size. rule_weight indexes a table in
   .rodata that no build changes, whose symbol gives its size. EDIT changes
   only the value of rule_mid. */
struct rule { short key; short flags; int val; };
#ifdef EDIT
#define MID 77
#else
#define MID 76
#endif
#define RULE __attribute__((used, section("rules"), aligned(8))) const struct rule
RULE rule_lo = { 4, 0, 40 };
RULE rule_mid = { 5, 1, MID };
RULE rule_hi = { 6, 0, 60 };
extern const struct rule __start_rules[] __attribute__((visibility("hidden")));
const struct rule *rules_end(void);
int rule_val(int key)
{
    const struct rule *end = rules_end();
    for (const struct rule *at = __start_rules; at < end; at++)
        if (at->key == key)
            return at->val;
    return 0;
}

static const int rule_weights[6] = { 3, 1, 4, 1, 5, 9 };
int rule_weight(unsigned key)
{
    return key < 6 ? rule_weights[key] : 0;
}
