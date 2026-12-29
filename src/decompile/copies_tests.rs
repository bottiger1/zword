//! Copies between two variables that are one (`copies`): the expected texts
//! are the source's, with the variables the source has.

use super::copies::apply;
use crate::types::register_locals::Named;

const HEAD: &str = "void f(uint32_t *rcx, float *rdx, uint64_t r8, uint32_t r9) {";

fn joined(body: &[&str]) -> Vec<String> {
    joined_before(body, &[])
}

/// With what an exception runs behind the body.
fn joined_before(body: &[&str], behind: &[&str]) -> Vec<String> {
    joined_named(body, behind, &[])
}

/// With variables (number, name, definitions) the loaded types name.
fn joined_named(body: &[&str], behind: &[&str], named: &[(&str, &str, usize)]) -> Vec<String> {
    let named: Vec<Named> = (named.iter())
        .map(|&(was, name, writes)| Named {
            was: was.to_owned(),
            name: name.to_owned(),
            writes,
        })
        .collect();
    let mut lines = vec![HEAD.to_owned()];
    lines.extend(body.iter().map(|line| format!("    {line}")));
    lines.push("}".to_owned());
    let routine: Vec<String> = behind.iter().map(|&line| line.to_owned()).collect();
    lines.extend(routine.iter().cloned());
    apply(&mut lines, &named);
    assert_eq!(lines[0], HEAD);
    assert_eq!(lines.split_off(lines.len() - routine.len()), routine);
    lines[1..lines.len() - 1]
        .iter()
        .map(|line| line[4..].to_owned())
        .collect()
}

#[track_caller]
fn stays(body: &[&str]) {
    assert_eq!(joined(body), body);
}

/// `float x = q[0]; while (x == y) x = next(q);`
#[test]
fn a_value_copied_into_the_variable_of_a_loop_is_that_variable() {
    assert_eq!(
        joined(&[
            "float v9, v11;",
            "float v8 = rdx[0];",
            "v9 = v8;",
            "v11 = rdx[1];",
            "rdx[2] = v8;",
            "while (v11 != v9) {",
            "    v9 = sub_1000(v9);",
            "}",
            "rdx[3] = v9;",
        ]),
        [
            "float v11;",
            "float v9 = rdx[0];",
            "v11 = rdx[1];",
            "rdx[2] = v9;",
            "while (v11 != v9) {",
            "    v9 = sub_1000(v9);",
            "}",
            "rdx[3] = v9;",
        ]
    );
    // Nothing names it before the value: it is declared there.
    assert_eq!(
        joined(&[
            "uint32_t v2, v5;",
            "v5 = 1;",
            "uint32_t v1 = *rcx;",
            "do {",
            "    v2 = v1;",
            "    v5 = v5 + v2;",
            "    v1 = v2 - 1;",
            "} while (v1 != 0);",
            "*rcx = v5;",
        ]),
        [
            "uint32_t v5;",
            "v5 = 1;",
            "uint32_t v2 = *rcx;",
            "do {",
            "    v5 = v5 + v2;",
            "    v2 = v2 - 1;",
            "} while (v2 != 0);",
            "*rcx = v5;",
        ]
    );
    // The end of the loop asks for the value before the change.
    stays(&[
        "uint32_t v2;",
        "uint32_t v1 = *rcx;",
        "do {",
        "    v2 = v1;",
        "    v1 = v2 - 1;",
        "} while (v2 != 0);",
    ]);
    // `int n = *p; for (i = n; i > 0; i = i - 1)`: `n` is not read again.
    assert_eq!(
        joined(&[
            "uint32_t v1 = *rcx;",
            "uint32_t v2 = v1;",
            "while (v2 > 3) {",
            "    v2 = v2 - 1;",
            "}",
            "*rcx = v2;",
        ]),
        [
            "uint32_t v1 = *rcx;",
            "while (v1 > 3) {",
            "    v1 = v1 - 1;",
            "}",
            "*rcx = v1;",
        ]
    );
}

/// `uint32_t n = r9;` with both unchanged is the parameter.
#[test]
fn a_second_name_of_a_parameter_goes() {
    assert_eq!(
        joined(&[
            "uint32_t v1 = r9;",
            "sub_1000(v1 /* r8=v1? */);",
            "*rcx = v1;"
        ]),
        ["sub_1000(r9 /* r8=r9? */);", "*rcx = r9;"]
    );
    // A parameter keeps the caller's value.
    stays(&["uint32_t v1 = r9;", "v1 = v1 + 1;", "*rcx = v1;"]);
    stays(&["uint32_t v1 = r9;", "r9 = 5;", "*rcx = v1;"]);
}

/// Both variables of one list: one name is left.
#[test]
fn the_list_loses_the_name() {
    assert_eq!(
        joined(&[
            "uint32_t *v1, *v2, v3;",
            "v1 = *(uint32_t **)r8;",
            "*v1 = 2;",
            "v2 = v1;",
            "v3 = *v2;",
            "*v2 = v3 + v3;",
        ]),
        [
            "uint32_t *v2, v3;",
            "v2 = *(uint32_t **)r8;",
            "*v2 = 2;",
            "v3 = *v2;",
            "*v2 = v3 + v3;",
        ]
    );
}

/// A swap, a value kept over a change of the other in a loop or behind a
/// jump, an array element read before the change: two variables.
#[test]
fn a_value_read_after_the_other_changed_stays_two() {
    stays(&[
        "uint32_t v1 = rcx[0];",
        "uint32_t v2 = rcx[1];",
        "uint32_t v3 = v1;",
        "v1 = v2;",
        "v2 = v3;",
        "rcx[0] = v1;",
        "rcx[1] = v2;",
        "sub_1000(v1, v2, v3);",
    ]);
    // `do { old = x; x = next(x); } while (x != old);`
    stays(&[
        "uint32_t v1 = *rcx;",
        "uint32_t v2;",
        "do {",
        "    v2 = v1;",
        "    v1 = sub_1000(v1);",
        "} while (v1 != v2);",
    ]);
    // The last value of the round before is read in the next.
    stays(&[
        "uint32_t v1 = *rcx;",
        "uint32_t v2 = 0;",
        "while (v1 != 0) {",
        "    sub_1000(v2);",
        "    v2 = v1;",
        "    v1 = rcx[v1];",
        "}",
    ]);
    stays(&[
        "uint32_t v1 = *rcx;",
        "uint32_t v2 = v1;",
        "L_1:",
        "v2 = v2 + 1;",
        "sub_1000(v1);",
        "if (v2 < 9) goto L_1;",
    ]);
    stays(&[
        "uint32_t v1 = *rcx;",
        "uint32_t v2 = v1;",
        "if (r8 != 0) v2 = 3;",
        "sub_1000(v1, v2);",
    ]);
    // Written and read by one line, in an order the line does not show.
    stays(&[
        "uint32_t v1 = *rcx;",
        "uint32_t v2 = v1;",
        "for (v2 = 0; v2 < v1; v2 = v2 + 1) {",
        "    sub_1000(v2);",
        "}",
    ]);
}

/// Another type or sign is another value; what has an address may change;
/// and a name the program gave stays.
#[test]
fn a_copy_that_converts_or_is_seen_elsewhere_stays() {
    stays(&[
        "uint32_t v1 = *rcx;",
        "int32_t v2 = v1;",
        "sub_1000(v2, v2);",
    ]);
    stays(&[
        "uint32_t v1 = *rcx;",
        "uint64_t v2 = v1;",
        "sub_1000(v2, v2);",
    ]);
    stays(&[
        "uint32_t v1 = *rcx;",
        "uint32_t v2 = v1;",
        "sub_1000(&v2);",
        "*rcx = v1;",
    ]);
    stays(&[
        "uint32_t v1 = *rcx;",
        "uint32_t v2 = v1;",
        "__op(rax=3, &rax=v2);",
        "*rcx = v1;",
    ]);
    stays(&[
        "extern uint32_t v1;",
        "uint32_t v2 = v1;",
        "sub_1000();",
        "*rcx = v2;",
    ]);
    stays(&[
        "uint32_t count = *rcx;",
        "uint32_t left = count;",
        "*rcx = left + count;",
    ]);
    // `left` never was what the call gives.
    stays(&[
        "uint32_t v1 = *rcx;",
        "uint32_t left = v1;",
        "v1 = sub_1000(left);",
        "rcx[1] = v1;",
    ]);
    // Its block would be empty.
    stays(&[
        "uint32_t v1 = *rcx;",
        "uint32_t v2;",
        "if (r8 == 0) {",
        "    v2 = v1;",
        "} else {",
        "    v2 = 7;",
        "}",
        "sub_1000(v2);",
    ]);
}

/// A name in a string is none; one in a comment tells of the value.
#[test]
fn strings_stay_and_comments_are_read() {
    assert_eq!(
        joined(&[
            "uint32_t v1 = *rcx;",
            "uint32_t v2 = v1;",
            r#"sub_1000("v2 (\"v1", v2 /* r8=v2? */); // v2"#,
            "*rcx = v1;",
        ]),
        [
            "uint32_t v1 = *rcx;",
            r#"sub_1000("v2 (\"v1", v1 /* r8=v1? */); // v1"#,
            "*rcx = v1;",
        ]
    );
    // The string is no use of `v1` behind the change of `v2`.
    assert_eq!(
        joined(&[
            "uint32_t v1 = *rcx;",
            "uint32_t v2 = v1;",
            "v2 = v2 + 1;",
            r#"sub_1000("v1", v2);"#,
        ]),
        [
            "uint32_t v1 = *rcx;",
            "v1 = v1 + 1;",
            r#"sub_1000("v1", v1);"#,
        ]
    );
    // The comment tells of the old value.
    stays(&[
        "uint32_t v1 = *rcx;",
        "uint32_t v2 = v1;",
        "v2 = v2 + 1;",
        "sub_1000(v2 /* r8=v1? */);",
    ]);
}

/// A value that only one way gives leaves the older one on the other.
#[test]
fn a_write_that_may_not_run_ends_no_value() {
    stays(&[
        "uint32_t v1 = *rcx;",
        "uint32_t v2 = v1;",
        "v1 = rcx[1];",
        "if (r8 == 0) v1 = 4;",
        "else v2 = 5;",
        "sub_1000(v2);",
        "sub_1000(v1);",
    ]);
    stays(&[
        "uint32_t v1 = *rcx;",
        "uint32_t v2 = v1;",
        "switch (r9) {",
        "case 1: v2 = 5;",
        "case 2: v1 = 7;",
        "}",
        "sub_1000(v2);",
    ]);
    // An exchange that failed gives the value found, and the one expected
    // is still read.
    stays(&[
        "uint32_t v1 = *rcx;",
        "uint32_t v2 = v1;",
        "v2 = __sync_val_compare_and_swap(rcx, v1, v1 + 1);",
        "if (v2 != v1) sub_1000(v2);",
    ]);
}

/// `Guard w(a); while (more) b = next(b); check(b);`: the clean-up of the
/// call reads `a`, which no line of the body does after `b = a`.
#[test]
fn a_value_an_exception_reads_is_not_written() {
    let body = [
        "uint32_t v1 = *rcx;",
        "uint32_t v2 = v1;",
        "while (r8 != 0) {",
        "    v2 = sub_1000(v2);",
        "}",
        "sub_1010(v2);",
    ];
    let one = [
        "uint32_t v1 = *rcx;",
        "while (r8 != 0) {",
        "    v1 = sub_1000(v1);",
        "}",
        "sub_1010(v1);",
    ];
    for name in ["v1", "v2"] {
        for line in [
            format!("    sub_1020({name});"),
            format!("    {name} = 0;"),
            format!("    __continue_in_body(0x1000); // rax = {name}"),
        ] {
            let pad = ["void landing_pad_1281() {", &line, "}"];
            assert_eq!(joined_before(&body, &pad), body, "{line}");
        }
    }
    let other = ["void landing_pad_1281() {", "    sub_1020(v3);", "}"];
    assert_eq!(joined_before(&body, &other), one);
}

/// `do .. while (r8 && (v2 = f(v1)) != v1);` reads `v1` after it wrote `v2`.
#[test]
fn a_condition_that_writes_goes_on() {
    stays(&[
        "uint32_t v1 = *rcx;",
        "uint32_t v2 = v1;",
        "do {",
        "    rcx[1] = v2;",
        "} while (r8 != 0 && (v2 = sub_1000(v1)) != v1);",
        "sub_1000(v2);",
    ]);
}

#[test]
fn a_copy_stays_where_a_name_would_go_with_it() {
    let body = [
        "bool v1, v2;",
        "if (r8 != 0) {",
        "    v1 = 1;",
        "    v2 = v1;",
        "    use(r9, v2);",
        "} else {",
        "    v2 = 0;",
        "}",
        "if (v2) other(r9);",
    ];
    let joined = joined(&body);
    assert!(!joined.iter().any(|line| line.contains("v2 = v1")));
    // `force` has one value of the two `v2` has, and `v2` no name.
    assert_eq!(joined_named(&body, &[], &[("v1", "force", 1)]), body);
    // Two variables of the source.
    let two = [("v1", "force", 1), ("v2", "again", 2)];
    assert_eq!(joined_named(&body, &[], &two), body);
    // One variable of it, and a name that no longer fits `v1`.
    for named in [
        &[("v1", "force", 1), ("v2", "force", 2)][..],
        &[("v2", "force", 2)],
        &[("v1", "force", 3)],
    ] {
        assert_eq!(joined_named(&body, &[], named), joined);
    }
}

#[test]
fn the_named_one_of_two_variables_is_kept() {
    let body = [
        "bool v1;",
        "bool v2;",
        "v1 = first(r8);",
        "v2 = v1;",
        "use(r9, v2);",
        "if (v2) other(r9);",
    ];
    let left = |name: &str| {
        [
            format!("bool {name};"),
            format!("{name} = first(r8);"),
            format!("use(r9, {name});"),
            format!("if ({name}) other(r9);"),
        ]
    };
    assert_eq!(joined_named(&body, &[], &[("v1", "force", 1)]), left("v1"));
    assert_eq!(joined_named(&body, &[], &[("v2", "force", 1)]), left("v2"));
}

/// `while (c->next && c->next->val < x->val) c = c->next; x->next = c->next;
/// c->next = x;`: the store goes through the node before the one read last.
#[test]
fn a_store_through_a_converted_variable_reads_it() {
    let body = |store: &str| {
        [
            "uint64_t v3;",
            "uint64_t v2 = r8;",
            "while (true) {",
            "    v3 = *(uint64_t*)v2;",
            "    if (v3 == 0 || r9 <= *(uint32_t*)(v3 + 8)) break;",
            "    v2 = v3;",
            "}",
            store,
        ]
        .map(str::to_owned)
    };
    for store in [
        "*(uint64_t*)v2 = r8;",
        "if (r9 != 0) *(uint64_t*)v2 = r8;",
        "*(uint32_t*)v2 += 1;",
        "**(uint64_t**)v2 = r8;",
        "use(v2);",
    ] {
        let body = body(store);
        stays(&body.each_ref().map(String::as_str));
    }
    // The node before is written over, and nothing reads it: one variable.
    let body = body("*(uint64_t*)v3 = r8;");
    let joined = joined(&body.each_ref().map(String::as_str));
    assert!(!joined.iter().any(|line| line.contains("v2 = v3")));
}

/// `if (c->val == k) *link = c->next; link = c; c = next;`: two values that
/// move on together.
#[test]
fn a_link_that_trails_a_node_is_no_copy_of_it() {
    stays(&[
        "uint64_t v3;",
        "uint64_t v1 = (uint64_t)rcx;",
        "uint64_t v2 = r8;",
        "while (true) {",
        "    v3 = *(uint64_t*)v2;",
        "    if (*(uint32_t*)(v2 + 8) == r9) {",
        "        *(uint64_t*)v1 = v3;",
        "        return;",
        "    }",
        "    if (v3 == 0) break;",
        "    v1 = v2;",
        "    v2 = v3;",
        "}",
    ]);
}
