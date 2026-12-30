//! Loads and slots used once (`fold_loads`): the expected texts are the
//! source's expressions.

use super::fold_loads::{addressed, apply};

const HEAD: [&str; 17] = [
    "struct s_1000_1 {",
    "    float field_0;",
    "    float field_4;",
    "    uint32_t field_8;",
    "};",
    "struct obj_28 {",
    "    float f_0;",
    "    float f_4;",
    "} __attribute__((packed));",
    "struct frame_f {",
    "    float slot_40;",
    "    float slot_3c;",
    "    uint32_t slot_38;",
    "    double slot_30;",
    "    struct obj_28 obj_28;",
    "} __attribute__((packed));",
    "float f(float *rcx, struct s_1000_1 *rdx, uint32_t r8) {",
];

fn folded(body: &[&str]) -> Vec<String> {
    folded_in(&HEAD, body, true)
}

fn folded_in(head: &[&str], body: &[&str], entered: bool) -> Vec<String> {
    folded_with(head, body, entered, true)
}

fn folded_with(head: &[&str], body: &[&str], entered: bool, frame: bool) -> Vec<String> {
    folded_behind(head, body, entered, frame, None)
}

/// With `behind` the text of what an exception runs in the frame.
fn folded_behind(
    head: &[&str],
    body: &[&str],
    entered: bool,
    frame: bool,
    behind: Option<&[&str]>,
) -> Vec<String> {
    let mut lines: Vec<String> = head.iter().map(|&line| line.to_owned()).collect();
    lines.extend(body.iter().map(|line| format!("    {line}")));
    lines.push("}".to_owned());
    let routine: Vec<String> = (behind.unwrap_or_default().iter())
        .map(|&line| line.to_owned())
        .collect();
    lines.extend(routine.iter().cloned());
    apply(&mut lines, entered, frame, behind.is_some());
    assert_eq!(lines[..head.len()], *head);
    assert_eq!(lines.split_off(lines.len() - routine.len()), routine);
    lines[head.len()..lines.len() - 1]
        .iter()
        .map(|line| line.strip_prefix("    ").unwrap().to_owned())
        .collect()
}

#[track_caller]
fn stays(body: &[&str]) {
    assert_eq!(folded(body), body);
}

/// `m[4] = 2.0f * q[3] * q[2] + 2.0f * q[0] * q[1];`: MSVC adds what it
/// loaded to itself.
#[test]
fn a_load_used_once_stands_where_it_is_used() {
    assert_eq!(
        folded(&[
            "float v3 = rcx[3];",
            "float v4 = *rcx;",
            "rdx->field_4 = (v3 + v3) * rcx[2] + (v4 + v4) * rcx[1];",
            "float v5 = rdx->field_0;",
            "return r8 < (v5 + v5) ? -v5 : 0.0f;",
        ]),
        [
            "rdx->field_4 = rcx[3] * 2.0f * rcx[2] + *rcx * 2.0f * rcx[1];",
            "float v5 = rdx->field_0;",
            "return r8 < (v5 + v5) ? -v5 : 0.0f;",
        ]
    );
    // The product stays one operand.
    assert_eq!(
        folded(&["float v1 = rcx[1];", "return rcx[0] / (v1 + v1);"]),
        ["return rcx[0] / (rcx[1] * 2.0f);"]
    );
    assert_eq!(
        folded(&[
            "float v1 = *(float*)(r8 + 0x10);",
            "float v2 = 1.0f /* 0x1000 */ / v1;",
            "if (rdx->field_4 > v2) {",
            "    return v2;",
            "}",
        ]),
        [
            "float v2 = 1.0f /* 0x1000 */ / *(float*)(r8 + 0x10);",
            "if (rdx->field_4 > v2) {",
            "    return v2;",
            "}",
        ]
    );
}

#[test]
fn a_load_does_not_move_past_what_may_change_it() {
    // A store through a pointer, which may be the same object.
    stays(&["float v1 = rcx[0];", "rdx->field_0 = 0.0f;", "return v1;"]);
    stays(&["float v1 = rcx[0];", "g_1000 = 0.0f;", "return v1;"]);
    // A call before the use, or in it.
    stays(&["float v1 = rcx[0];", "use(rcx);", "return v1;"]);
    stays(&["float v1 = rcx[0];", "return use(rcx) + v1;"]);
    stays(&[
        "float v1 = rcx[0];",
        "float v2 = (*v9)(rcx);",
        "return v1 + v2;",
    ]);
    // Its pointer or its index.
    stays(&[
        "float v1 = rcx[r8];",
        "r8 = r8 + 1;",
        "return v1 * rcx[r8];",
    ]);
    stays(&[
        "float *v7 = rcx;",
        "float v1 = v7[0];",
        "v7 = v7 + 1;",
        "return v1 * v7[0];",
    ]);
    // Another block may run more or less often, or later.
    stays(&[
        "float v1 = rcx[0];",
        "while (r8 != 0) {",
        "    rdx->field_0 = rdx->field_0 + v1;",
        "    r8 = r8 - 1;",
        "}",
    ]);
    stays(&["float v1 = rcx[0];", "L_1000:", "rdx->field_0 = v1;"]);
    // A store that reads what it changes, in every place it may be.
    for store in ["frame.slot_40 += v2;", "rcx[1] += v2;", "gi += v2;"] {
        stays(&["float v1 = frame.slot_40;", store, "return v1;"]);
        stays(&["float v1 = rcx[1];", store, "return v1;"]);
    }
    // The load runs whichever way the condition before it turns out.
    stays(&["float v1 = rcx[0];", "return r8 != 0 ? v1 : 1.0f;"]);
    stays(&[
        "float v1 = rcx[0];",
        "if (r8 != 0 && v1 > 1.0f) {",
        "    r8 = 1;",
        "}",
    ]);
}

/// `float t = a[g]; f(); return t;`: a global in the address of a load is
/// memory a call or a store may change, as what the load reads is.
#[test]
fn a_load_whose_address_names_a_global_stays() {
    for index in ["g_1000", "gi", "Class::count"] {
        let load = format!("float v1 = rcx[{index}];");
        for between in [
            "use(r8);",
            "uint32_t v2 = use(r8);",
            "rdx->field_8 = 1;",
            "*v9 = 1;",
            "g_1000 = r8;",
            "Class::count = 1;",
            "_InterlockedIncrement(&gi);",
            "_mm_mfence();",
            "gi++;",
        ] {
            stays(&[&load, between, "return v1;"]);
        }
        stays(&[&load, "if (r8 != 0) {", "    use(r8);", "}", "return v1;"]);
    }
    stays(&["float v1 = gf;", "use(r8);", "return v1;"]);
}

#[test]
fn a_load_used_otherwise_stays() {
    // Twice, not as a sum of itself.
    stays(&["float v1 = rcx[0];", "return v1 * v1;"]);
    stays(&["float v1 = rcx[0];", "return (v1 + v1) * v1;"]);
    // Assigned again, and with its address used.
    stays(&["float v1 = rcx[0];", "v1 = v1 + 1.0f;", "return v1;"]);
    stays(&["float v1 = rcx[0];", "return *(uint32_t*)&v1;"]);
    // A conversion the declaration makes.
    stays(&["double v1 = rcx[0];", "return v1 / 3.0;"]);
    stays(&["float v1 = rdx->field_8;", "return v1 / 3.0f;"]);
}

/// The frame of a function is no memory its caller can point at.
#[test]
fn a_slot_passes_stores_to_other_places() {
    let body = [
        "float v1 = frame.slot_40;",
        "frame.slot_3c = 0.0f;",
        "rdx->field_0 = 1.0f;",
        "return v1;",
    ];
    assert_eq!(
        folded(&body),
        [
            "frame.slot_3c = 0.0f;",
            "rdx->field_0 = 1.0f;",
            "return frame.slot_40;"
        ]
    );
    // What it points at has its address taken, which changes no pointer; the
    // address of the pointer itself may.
    let with = |last| [&body[..3], &[last]].concat();
    assert_eq!(
        folded(&with("return v1 + *(float*)&rdx->field_8;")).len(),
        3
    );
    stays(&with("return v1 + *(float*)&rdx;"));
    // A part of a function works on the frame of another, whose address the
    // register may hold.
    assert_eq!(folded_in(&HEAD, &body, false), body);
    // The slot itself, the object around it, a store of more bytes and one
    // through a pointer made here.
    for store in [
        "frame.slot_40 = 0.0f;",
        "*(uint128_t*)&frame.slot_40 = 0;",
        "v9[0] = 0.0f;",
        "g_1000 = 0;",
        // Through a pointer the caller's object holds, which this function
        // may have pointed at the slot.
        "rdx->field_8[0] = 0.0f;",
        "rdx->field_8->field_0 = 0.0f;",
        "rcx[1][2] = 0.0f;",
    ] {
        stays(&["float v1 = frame.slot_40;", store, "return v1;"]);
    }
    stays(&[
        "float v1 = frame.obj_28.f_0;",
        "frame.obj_28 = v9;",
        "return v1;",
    ]);
}

/// `s = a * b + c * d; s += e * g;` with the sum kept in the frame.
#[test]
fn a_sum_kept_in_a_slot_is_one_sum() {
    assert_eq!(
        folded(&[
            "float v1, v2, v3;",
            "frame.slot_40 = v1 * v2 + v3 * rcx[1];",
            "float v4 = rcx[2];",
            "frame.slot_40 = frame.slot_40 + v3 * v4;",
            "return frame.slot_40 * v4;",
        ]),
        [
            "float v1, v2, v3;",
            "float v4 = rcx[2];",
            "frame.slot_40 = v1 * v2 + v3 * rcx[1] + v3 * v4;",
            "return frame.slot_40 * v4;",
        ]
    );
    assert_eq!(
        folded(&[
            "frame.slot_40 = rcx[0] + rcx[1];",
            "frame.slot_40 = rcx[2] - frame.slot_40;",
        ]),
        ["frame.slot_40 = rcx[2] - (rcx[0] + rcx[1]);"]
    );
}

#[test]
fn a_store_something_may_read_stays() {
    // The callee was given the frame, or a pointer may be one into it.
    stays(&[
        "frame.slot_40 = rcx[0] + rcx[1];",
        "use(&frame.obj_28);",
        "frame.slot_40 = frame.slot_40 + rcx[2];",
    ]);
    stays(&[
        "frame.slot_40 = rcx[0] + rcx[1];",
        "frame.slot_40 = frame.slot_40 + *(float*)(r8 + 4);",
    ]);
    stays(&[
        "frame.slot_40 = rcx[0] + rcx[1];",
        "frame.slot_40 = frame.slot_40 + *(float*)&frame.slot_40;",
    ]);
    // Read twice, or before the second store.
    stays(&[
        "frame.slot_40 = rcx[0] + rcx[1];",
        "frame.slot_40 = frame.slot_40 * frame.slot_40;",
    ]);
    stays(&[
        "frame.slot_40 = rcx[0] + rcx[1];",
        "rdx->field_4 = frame.slot_40;",
        "frame.slot_40 = frame.slot_40 + rcx[2];",
    ]);
    // The store converts: a double sum in a float, a number in an integer.
    stays(&[
        "double v1, v2;",
        "frame.slot_40 = v1 * v2;",
        "frame.slot_40 = frame.slot_40 + rcx[2];",
    ]);
    stays(&[
        "frame.slot_38 = r8 * 3;",
        "frame.slot_38 = frame.slot_38 + r8;",
    ]);
    // What the value was made of has changed.
    stays(&[
        "float v1, v2;",
        "frame.slot_40 = v1 * v2;",
        "v1 = 0.0f;",
        "frame.slot_40 = frame.slot_40 + v1;",
    ]);
}

/// `m[0][1] = 2.0f * q.x * q.y - 2.0f * q.w * q.z;` with the types the
/// debug information gives.
#[test]
fn a_member_of_a_known_type_stands_where_it_is_used() {
    let head = ["void f(const struct Quaternion &q, struct Pose *rdx, struct matrix &m) {"];
    let fold = |body: &[&str]| folded_in(&head, body, true);
    assert_eq!(
        fold(&[
            "float v1 = q.x;",
            "float v2 = q.w;",
            "m.v[0][1] = (v1 + v1) * q.y - (v2 + v2) * q.z;",
            "float v3 = rdx->origin.x;",
            "float v4 = m.v[1][0];",
            "m.v[0][0] = v3 - v4;",
        ]),
        [
            "m.v[0][1] = q.x * 2.0f * q.y - q.w * 2.0f * q.z;",
            "m.v[0][0] = rdx->origin.x - m.v[1][0];",
        ]
    );
    // A store in another object may change it, as a call may; a member of
    // another type and an object no declaration names say nothing.
    for body in [
        ["float v1 = q.x;", "m.v[0][0] = 0.0f;", "rdx->x = v1;"],
        ["float v1 = m.v[0][0];", "use(rdx);", "rdx->x = v1;"],
        ["float v1 = m.v[r8][0];", "r8 = r8 + 1;", "rdx->x = v1;"],
        ["float v1 = *(float*)&q.n;", "use(rdx);", "rdx->x = v1;"],
        ["float v1 = Class::at.x;", "r8 = 1;", "rdx->x = v1;"],
        ["float v1 = (float)q.n;", "r8 = 1;", "rdx->x = v1;"],
    ] {
        assert_eq!(fold(&body), body);
    }
    // Neither does a structure the text lays out with another type.
    let head = [
        "struct s_1000_1 {",
        "    uint32_t field_0;",
        "};",
        "void f(struct s_1000_1 *rcx) {",
    ];
    let body = ["float v1 = rcx->field_0;", "rcx->field_0 = v1;"];
    assert_eq!(folded_in(&head, &body, true), body);
}

/// `v5` of `double &v5`, a global `v41` and a `frame` of the program are
/// memory, which the pointer of the load may reach.
#[test]
fn an_object_of_the_program_is_no_variable_whatever_its_name() {
    let head = ["float f(float *rcx, float &v5, struct Frame &frame, float *&v6) {"];
    let global = "extern float v41;";
    let pointer = "extern float *v42;";
    for store in [
        "v5 = 2.0f;",
        "v41 = 2.0f;",
        "*v42 = 2.0f;",
        "v42 = rcx;",
        "*v6 = 2.0f;",
        "v6 = rcx;",
        "frame.x = 2.0f;",
    ] {
        for load in [
            "float v1 = rcx[0];",
            "float v1 = *(float*)(rcx + 8);",
            "float v1 = v6[1];",
            "float v1 = frame.y;",
        ] {
            let body = [global, pointer, load, store, "return v1;"];
            assert_eq!(folded_with(&head, &body, true, false), body);
        }
    }
    // One of the text's own of the same form is passed.
    let body = [
        global,
        "float v1 = rcx[0];",
        "float v2 = 2.0f;",
        "return v1 * v2;",
    ];
    assert_eq!(
        folded_with(&head, &body, true, false),
        [global, "float v2 = 2.0f;", "return rcx[0] * v2;"]
    );
    // A sum in a slot, beside stores in the program's objects.
    for store in ["v5 = 2.0f;", "v41 = 2.0f;"] {
        let head = [
            &HEAD[..HEAD.len() - 1],
            &["float f(float *rcx, float &v5) {"],
        ]
        .concat();
        let body = [
            global,
            "frame.slot_40 = rcx[0] * rcx[2];",
            store,
            "frame.slot_40 = frame.slot_40 + rcx[1];",
            "return frame.slot_40;",
        ];
        assert_eq!(folded_with(&head, &body, true, true), body);
    }
}

/// `draw(s->shade, 2); if (*n == 3) return; g_seen = n[1];`: what is loaded
/// for one argument, one condition or one store.
#[test]
fn an_integer_loaded_for_one_reader_stands_there() {
    let head = [
        "struct s_1000_1 {",
        "    uint32_t field_0;",
        "    struct s_1000_1 *field_8;",
        "    int16_t field_10;",
        "};",
        "void f(struct s_1000_1 *rcx, uint32_t *rdx, uint64_t r8) {",
        "    extern uint64_t *g_4000;",
        "    extern uint64_t g_4008[], g_4018;",
        "    extern uint32_t g_400c, g_4010;",
    ];
    let shown = |body: &[&str]| folded_in(&head, body, true);
    for (body, line) in [
        (
            ["uint32_t v1 = rcx->field_0;", "sub_2000(v1, 2);"],
            "sub_2000(rcx->field_0, 2);",
        ),
        (
            ["uint32_t v1 = *rdx;", "if (v1 == 3) return;"],
            "if (*rdx == 3) return;",
        ),
        (
            ["uint32_t v1 = rdx[1];", "rcx->field_0 = v1;"],
            "rcx->field_0 = rdx[1];",
        ),
        // The same bits as a signed number, and as they are declared.
        (
            ["int32_t v1 = rdx[1];", "sub_2000(v1);"],
            "sub_2000((int32_t)rdx[1]);",
        ),
        (
            ["int32_t v1 = rdx[1];", "return (uint32_t)v1 >> 2;"],
            "return rdx[1] >> 2;",
        ),
        (
            ["int16_t v1 = rcx->field_10;", "return sub_2000(v1);"],
            "return sub_2000(rcx->field_10);",
        ),
        (
            ["uint64_t *v1 = g_4000;", "sub_2000(v1);"],
            "sub_2000(g_4000);",
        ),
        (
            ["struct s_1000_1 *v1 = rcx->field_8;", "v1->field_0 = 1;"],
            "rcx->field_8->field_0 = 1;",
        ),
        (
            [
                "struct s_1000_1 *v1 = *(struct s_1000_1 **)(r8 + 8);",
                "v1->field_0 = 1;",
            ],
            "(*(struct s_1000_1 **)(r8 + 8))->field_0 = 1;",
        ),
        (
            ["uint32_t v1 = g_4010;", "sub_2000(v1);"],
            "sub_2000(g_4010);",
        ),
        (
            ["uint32_t *v1 = (uint32_t *)g_4000;", "return v1[5] < 1;"],
            "return ((uint32_t *)g_4000)[5] < 1;",
        ),
        (
            ["uint64_t *v1 = *(uint64_t **)r8;", "(*v1[4])(r8, 2);"],
            "(*(*(uint64_t **)r8)[4])(r8, 2);",
        ),
        (
            [
                "uint64_t *v1 = *(uint64_t **)r8;",
                "(*v1[4])(r8 /*~ not passed: table pointer v1, ? */);",
            ],
            "(*(*(uint64_t **)r8)[4])(r8 /*~ not passed: table pointer, ? */);",
        ),
        // The function called is read before the call too.
        (
            [
                "uint64_t v1 = *(uint64_t*)(r8 + 8);",
                "uint64_t v2 = (*(uint64_t*)(v1 + 0x10))(r8);",
            ],
            "uint64_t v2 = (*(uint64_t*)(*(uint64_t*)(r8 + 8) + 0x10))(r8);",
        ),
    ] {
        assert_eq!(shown(&body), [line], "{body:?}");
    }
}

/// C does not say whether `v1` in `v1 + g()` is read before `g` runs, nor in
/// what order two arguments are computed; what is behind a condition may not
/// run; another type is another number; and what a comment tells of stays.
#[test]
fn an_integer_stays_where_its_load_would_be_another() {
    let head = [
        "struct s_1000_1 {",
        "    uint32_t field_0;",
        "    uint16_t field_8;",
        "};",
        "void f(struct s_1000_1 *rcx, uint32_t *rdx, uint64_t r8) {",
    ];
    for body in [
        &["uint32_t v1 = rdx[1];", "return v1 + sub_2000();"][..],
        &["uint32_t v1 = rdx[1];", "rcx->field_0 = v1 + sub_2000();"],
        &["uint32_t v1 = rdx[1];", "sub_3000(sub_2000(), v1);"],
        &["uint32_t v1 = rdx[1];", "sub_3000(r8 && v1);"],
        &["uint32_t v1 = rdx[1];", "if (r8 == 0) sub_3000(v1);"],
        &["uint32_t v1 = rdx[1];", "sub_2000();", "sub_3000(v1);"],
        &[
            "uint32_t v1 = rdx[1];",
            "rcx->field_0 = 5;",
            "sub_3000(v1);",
        ],
        &["int32_t v1 = rcx->field_8;", "sub_3000(v1);"],
        &["int64_t v1 = rcx->field_0;", "sub_3000(v1);"],
        &["uint64_t v1 = rcx->field_0;", "sub_3000(v1);"],
        &["uint32_t v1 = rdx[1];", "sub_3000(v1 /* r8=v1? */);"],
        &["uint32_t v1 = rdx[1];", "sub_3000(v1, v1);"],
        &["uint32_t *v1 = rdx + 1;", "sub_3000(v1);"],
    ] {
        assert_eq!(folded_in(&head, body, true), body);
    }
}

/// `o->f(3)` through a class's named table reads the table itself: a load of
/// it that only the comment of the call names is none. A table something
/// reads, or another comment tells of, stays.
#[test]
fn a_table_only_a_comment_names_is_not_loaded() {
    let load = "uint64_t *v1 = o->__vftable;";
    let head = ["void f(struct Lamp *o, uint32_t *rdx) {"];
    let shown = |body: &[&str]| folded_in(&head, body, true);
    assert_eq!(
        shown(&[
            load,
            "rdx[1] = 5;",
            "uint32_t v2 = o->__vftable->dim(o, 3 /*~ not passed: table pointer v1, ? */);",
            "sub_2000(v2, v2);",
        ]),
        [
            "rdx[1] = 5;",
            "uint32_t v2 = o->__vftable->dim(o, 3 /*~ not passed: table pointer, ? */);",
            "sub_2000(v2, v2);",
        ]
    );
    for call in [
        "o->__vftable->dim(o, v1);",
        "o->__vftable->dim(o /*~ not passed: table pointer v1, r9=v1? */);",
        "o->__vftable->dim(o /* v1 */);",
        "o->__vftable->dim(o /*~ not passed: table pointer v12 */);",
    ] {
        assert_eq!(shown(&[load, call]), [load, call]);
    }
    let other = "uint64_t *v1 = sub_2000(o);";
    let call = "o->__vftable->dim(o /*~ not passed: table pointer v1 */);";
    assert_eq!(shown(&[other, call]), [other, call]);
}

/// A string says nothing of the variables and brackets of the code: the
/// variable stays where only a string names it, and the string stays as it
/// is where the code does.
#[test]
fn a_string_is_no_reader_and_no_bracket() {
    let head = ["void f(uint32_t *rcx, uint32_t *rdx, uint64_t r8) {"];
    let shown = |body: &[&str]| folded_in(&head, body, true);
    let load = "uint32_t v1 = *rcx;";
    for reader in [
        r#"sub_2000("v1");"#,
        r#"sub_2000("a \"v1\" // v1 /*");"#,
        r#"sub_2000('"', "v1", '\'');"#,
        // What the call returns stands beside the value.
        r#"if (sub_2000("size (") == v1) {"#,
        r#"rdx[1] = (sub_2000("\"((") ^ v1) & 255;"#,
        r#"rdx[1] = sub_2000('(', "\\") + v1;"#,
        r#"rdx[1] = sub_2000(2 /* ( */) + v1;"#,
    ] {
        let body = match reader.ends_with('{') {
            true => vec![load, reader, "    return 7;", "}"],
            false => vec![load, reader],
        };
        assert_eq!(shown(&body), body);
    }
    for (reader, new) in [
        (r#"sub_2000("v1 (", v1);"#, r#"sub_2000("v1 (", *rcx);"#),
        (
            r#"sub_2000(')', v1, "// \"v1");"#,
            r#"sub_2000(')', *rcx, "// \"v1");"#,
        ),
        // `&&` and `?` of a string choose nothing.
        (
            r#"sub_2000("a && b ? c", v1);"#,
            r#"sub_2000("a && b ? c", *rcx);"#,
        ),
    ] {
        assert_eq!(shown(&[load, reader]), [new]);
    }
    // A string that spells a note is none.
    let note = r#"sub_2000("not passed: table pointer v1", 3);"#;
    assert_eq!(shown(&["uint64_t *v1 = r8->__vftable;", note])[1], note);
}

/// `v1 + f<int>(p)`: whatever stands before a bracket, it may be a call.
#[test]
fn a_load_stays_beside_a_call_of_any_spelling() {
    let head = [
        "struct s_1000_1 {",
        "    uint32_t field_0;",
        "};",
        "void f(struct s_1000_1 *rcx, float *rdx, uint64_t r8) {",
    ];
    for call in [
        "f<int>(rcx)",
        "Shelf::slot_1/*~*/(rcx, 1)",
        "Shelf::slot_1 /*~*/ (rcx, 1)",
        "Shelf::operator+(rcx, 1)",
        "Shelf::operator+=(rcx, 1)",
        "Shelf::operator*(rcx)",
        "Shelf::operator()(rcx, 1)",
        "Shelf::operator[](rcx, 1)",
        "Shelf::sqrtf(rcx)",
        "(*(uint64_t*)(r8 + 8))(rcx)",
        "`f'(rcx)",
    ] {
        for (load, result) in [
            ("uint32_t v1 = rcx->field_0;", "uint32_t"),
            ("float v1 = *rdx;", "float"),
        ] {
            let beside = format!("return {call} + v1;");
            let passed = format!("{result} v2 = {call};");
            for body in [&[load, &beside][..], &[load, &passed, "return v2 + v1;"]] {
                assert_eq!(folded_in(&head, body, true), body);
            }
        }
    }
    // The arguments are read before any of them runs.
    assert_eq!(
        folded_in(
            &head,
            &["uint32_t v1 = rcx->field_0;", "f<int>(rcx, v1 + 1);"],
            true
        ),
        ["f<int>(rcx, rcx->field_0 + 1);"]
    );
}

/// `(uint16_t)(v1 + v1)` is a sum of integers: `2.0` would make it a number,
/// which above 65535 is no `uint16_t`.
#[test]
fn twice_an_integer_is_no_floating_point_product() {
    let head = ["uint64_t f(uint16_t *rcx, int8_t *rdx, uint32_t *r8, uint64_t *r9) {"];
    for body in [
        ["uint16_t v1 = rcx[2];", "return (uint16_t)(v1 + v1);"],
        ["int8_t v1 = rdx[2];", "return (uint8_t)(v1 + v1);"],
        ["uint32_t v1 = r8[2];", "return (v1 + v1) | 1;"],
        ["uint64_t v1 = r9[2];", "return (v1 + v1);"],
    ] {
        assert_eq!(folded_in(&head, &body, true), body);
    }
}

/// `__try { x.u = 3; v = p[2]; x.u = 4; .. } __except (1) { return x.u; }`:
/// where the load faults the handler finds 3.
#[test]
fn a_load_that_may_fault_stays_before_what_a_handler_reads() {
    let guarded =
        |body: &[&str], behind: &[&str]| folded_behind(&HEAD, body, true, true, Some(behind));
    for store in [
        "frame.slot_40 = 4.0f;",
        "home_18 = 4.0f;",
        "local_18 = 4.0f;",
    ] {
        let body = [
            "float home_18, local_18;",
            "float v1 = rcx[2];",
            store,
            "rdx->field_4 = v1 * rcx[0];",
        ];
        assert_eq!(guarded(&body, &[]), body);
        // Nothing sees it in between without a handler.
        assert_eq!(
            folded(&body),
            [body[0], store, "rdx->field_4 = rcx[2] * rcx[0];"]
        );
    }
    // The product is what the handler reads where `rcx[2]` faults.
    let sum = [
        "frame.slot_40 = rcx[0] * rcx[1];",
        "frame.slot_40 = frame.slot_40 + rcx[2] * rcx[3];",
    ];
    assert_eq!(guarded(&sum, &[]), sum);
    assert_eq!(
        folded(&sum),
        ["frame.slot_40 = rcx[0] * rcx[1] + rcx[2] * rcx[3];"]
    );
    // A variable of the body is seen where the handler names it.
    let two = [
        "float v1 = rcx[2];",
        "float v2 = rcx[3];",
        "rdx->field_4 = v1 * rcx[0] - v2;",
    ];
    assert_eq!(
        guarded(&two, &[]),
        ["rdx->field_4 = rcx[2] * rcx[0] - rcx[3];"]
    );
    let kept = guarded(
        &["float v2;", two[0], "v2 = r8;", "rdx->field_4 = v1 * v2;"],
        &["void landing_pad_1010() {", "    sub_1200(v2);", "}"],
    );
    assert_eq!(kept[1], two[0]);
}

/// `q[2] = (p[2] + d[2]) * 0.5f` with other statements between, as cl and g++
/// schedule them.
#[test]
fn a_sum_used_once_stands_where_it_is_used() {
    for (body, expected) in [
        (
            vec![
                "float v1 = rcx[0] + rdx->field_4;",
                "rdx->field_0 = v1 * 0.5f;",
            ],
            vec!["rdx->field_0 = (rcx[0] + rdx->field_4) * 0.5f;"],
        ),
        // A value of variables passes a store.
        (
            vec![
                "float v1 = rcx[0];",
                "float v2 = v1 * v1 /* 0x2000 */;",
                "rcx[1] = v1;",
                "rcx[2] = v1 - v2;",
            ],
            vec![
                "float v1 = rcx[0];",
                "rcx[1] = v1;",
                "rcx[2] = v1 - v1 * v1 /* 0x2000 */;",
            ],
        ),
        // A sum keeps its brackets on the right of a sum, and a product on
        // the right of a product.
        (
            vec!["float v1 = rcx[0] + rcx[1];", "rcx[2] = v1 + rcx[3];"],
            vec!["rcx[2] = rcx[0] + rcx[1] + rcx[3];"],
        ),
        (
            vec![
                "float v1 = rcx[0] - rcx[1];",
                "rcx[2] = v1 - rcx[3] * 2.0f;",
            ],
            vec!["rcx[2] = rcx[0] - rcx[1] - rcx[3] * 2.0f;"],
        ),
        (
            vec![
                "float v1 = rcx[0] + rcx[1];",
                "rcx[2] = rcx[3] - v1 - rcx[4];",
            ],
            vec!["rcx[2] = rcx[3] - (rcx[0] + rcx[1]) - rcx[4];"],
        ),
        (
            vec![
                "float v1 = rcx[0] + rcx[1];",
                "rcx[2] = rcx[3] * v1 + rcx[4];",
            ],
            vec!["rcx[2] = rcx[3] * (rcx[0] + rcx[1]) + rcx[4];"],
        ),
        (
            vec!["float v1 = rcx[0] - rcx[1];", "rcx[2] = rcx[3] - v1;"],
            vec!["rcx[2] = rcx[3] - (rcx[0] - rcx[1]);"],
        ),
        (
            vec!["float v1 = rcx[0] * rcx[1];", "rcx[2] = rcx[3] * v1;"],
            vec!["rcx[2] = rcx[3] * (rcx[0] * rcx[1]);"],
        ),
        (
            vec![
                "float v1 = rcx[0] / rcx[1];",
                "rcx[2] = v1 * rcx[3] + 1.0f;",
            ],
            vec!["rcx[2] = rcx[0] / rcx[1] * rcx[3] + 1.0f;"],
        ),
        (
            vec!["float v1 = rcx[0] + rcx[1];", "rcx[2] = -v1;"],
            vec!["rcx[2] = -(rcx[0] + rcx[1]);"],
        ),
        (
            vec!["float v1 = rcx[0] + rcx[1];", "rdx->field_8 = (int32_t)v1;"],
            vec!["rdx->field_8 = (int32_t)(rcx[0] + rcx[1]);"],
        ),
        (
            vec![
                "float v1 = rcx[0] + rcx[1];",
                "if (v1 > 2.0f) {",
                "    rcx[2] = 0.0f;",
                "}",
            ],
            vec!["if (rcx[0] + rcx[1] > 2.0f) {", "    rcx[2] = 0.0f;", "}"],
        ),
        (
            vec!["float v1 = rcx[0] - rcx[1];", "rcx[2] += v1;"],
            vec!["rcx[2] += rcx[0] - rcx[1];"],
        ),
        (
            vec!["float v1 = rcx[0] * 2.0f;", "return v1;"],
            vec!["return rcx[0] * 2.0f;"],
        ),
        // Conversions that are written, and one argument of one call.
        (
            vec!["double v1 = (double)rcx[1];", "sub_1000(r8, v1);"],
            vec!["sub_1000(r8, (double)rcx[1]);"],
        ),
        (
            vec![
                "float v1 = (float)r8;",
                "rcx[1] = 2.0f;",
                "rcx[2] = v1 / 3.0f;",
            ],
            vec!["rcx[1] = 2.0f;", "rcx[2] = (float)r8 / 3.0f;"],
        ),
    ] {
        assert_eq!(folded(&body), expected);
    }
}

#[test]
fn a_sum_does_not_move_past_what_may_change_it() {
    // A store, a call, and a variable of its own that is given a new value.
    for between in [
        "rcx[1] = 2.0f;",
        "rdx->field_8 = 2;",
        "sub_1000();",
        "v3 = 2.0f;",
        "uint32_t v4 = *(volatile uint32_t*)(rdx + 1);",
        "L_1000:",
    ] {
        stays(&[
            "float v3 = rcx[4];",
            "rcx[9] = v3;",
            "float v1 = rcx[0] + v3;",
            between,
            "rcx[2] = v1 * v3;",
            "rcx[3] = v3;",
        ]);
    }
    // Of variables alone: what is given a value, and what a pointer reaches.
    stays(&[
        "float v3 = rcx[4];",
        "float v1 = v3 * v3;",
        "v3 = 2.0f;",
        "rcx[2] = v1 * v3;",
    ]);
    stays(&[
        "float v3 = rcx[4];",
        "float v1 = v3 * v3;",
        "if (r8 > 2) v3 = 2.0f;",
        "rcx[2] = v1 * v3;",
    ]);
    // A slot of the frame is memory.
    stays(&[
        "float local_18 = rcx[4];",
        "float v1 = local_18 * local_18;",
        "*(float*)(rsp + 0x18) = 2.0f;",
        "rcx[2] = v1 * rcx[3];",
    ]);
    stays(&[
        "float v3 = rcx[4];",
        "sub_1000(&v3);",
        "float v1 = v3 * v3;",
        "rcx[1] = 2.0f;",
        "rcx[2] = v1 * v3;",
    ]);
}

/// `if (v3 > 2 || (v2 = rcx[1]) > 2 || v1 > 3)` reads `v1` after `v2` has
/// its next value.
#[test]
fn a_value_does_not_move_behind_an_assignment_its_reader_makes_first() {
    for reader in [
        "if (rcx[7] > xmm1 || (int32_t)(v2 = *(uint32_t*)(rdx + 4)) > 2 || rcx[3] > v1) {",
        "if ((v2 = *(uint32_t*)(rdx + 4)) > 2 && v1 > 3.0f) {",
        "if ((float)(v2 = r8) > v1) {",
        "if (v1 > (float)(v2 = r8)) {",
        "if (((v2 += r8) & 1) != 0 | v1 > 3.0f) {",
        "if (((v2 <<= 1) & 1) != 0 | v1 > 3.0f) {",
        "switch ((v2 = r8) + (int32_t)v1) {",
        "rcx[6] = (float)(v2 = r8) * v1;",
        "rcx[(uint32_t)v1] = (float)(v2 = r8);",
        "rcx[(uint32_t)v1] = v2 = r8;",
        "sub_1000(v2 = r8, v1);",
        "return (float)(v2 = r8) - v1;",
        "v2 = r8, rcx[6] = v1;",
    ] {
        for value in ["float v1 = (float)v2;", "float v1 = rcx[v2];"] {
            let mut body = vec!["uint32_t v2 = r9;", value, reader];
            if reader.ends_with('{') {
                body.extend(["    rcx[2] = (float)v2;", "}"]);
            }
            stays(&body);
        }
    }
    // A call that runs before the arguments are all read, or beside them.
    for value in ["float v1 = rcx[0] * rcx[1];", "float v1 = rcx[0];"] {
        for reader in [
            "sub_1000(sub_2000(rcx), v1);",
            "sub_1000(v1, sub_2000(rcx));",
            "rdx->field_8 = sub_1000(rcx) + v1;",
            "if (v1 > sub_1000(rcx)) {",
            "(*sub_1000(rcx))(v1);",
        ] {
            let mut body = vec![value, reader];
            if reader.ends_with('{') {
                body.extend(["    return;", "}"]);
            }
            stays(&body);
        }
    }
    // A load of memory the reader stores in first, for a value that is one
    // of memory and for a plain load.
    for value in [
        "float v1 = rcx[0] * rcx[1];",
        "float v1 = rcx[0];",
        "float v1 = rcx->field_8;",
    ] {
        stays(&[
            value,
            "if ((rcx[1] = r8) > 2 | v1 > 3.0f) {",
            "    return;",
            "}",
        ]);
        stays(&[value, "rcx[2] = (float)(*rdx = r8) + v1;"]);
    }
    // What is assigned last, or is none of the value's, changes nothing.
    for (body, expected) in [
        (
            vec![
                "float v3 = rcx[4];",
                "float v1 = v3 * v3;",
                "v3 = v1 + 1.0f;",
            ],
            vec!["float v3 = rcx[4];", "v3 = v3 * v3 + 1.0f;"],
        ),
        (
            vec![
                "float v1 = frame.slot_40 * 2.0f;",
                "sub_1000(&frame.slot_38, v1);",
            ],
            vec!["sub_1000(&frame.slot_38, frame.slot_40 * 2.0f);"],
        ),
        (
            vec![
                "float v3 = rcx[4];",
                "uint32_t v2 = r9;",
                "float v1 = v3 * v3;",
                "if ((v2 = r8) > 2 || v1 >= v3) {",
                "    rcx[2] = (float)v2;",
                "}",
            ],
            vec![
                "float v3 = rcx[4];",
                "uint32_t v2 = r9;",
                "if ((v2 = r8) > 2 || v3 * v3 >= v3) {",
                "    rcx[2] = (float)v2;",
                "}",
            ],
        ),
    ] {
        assert_eq!(folded(&body), expected);
    }
}

#[test]
fn a_sum_used_otherwise_stays() {
    for body in [
        // In a loop, or where it may not run.
        &[
            "float v1 = rcx[0] + rcx[1];",
            "while (r8 < 4) {",
            "    rcx[2] = v1 * rcx[2];",
            "}",
        ][..],
        &[
            "float v1 = rcx[0] + rcx[1];",
            "while (v1 > rcx[2]) {",
            "    rcx[2] = 1.0f;",
            "}",
        ],
        &[
            "float v1 = rcx[0] + rcx[1];",
            "if (r8 == 1 && v1 > 2.0f) {",
            "    r8 = 0;",
            "}",
        ],
        &[
            "float v1 = rcx[0] + rcx[1];",
            "rcx[2] = r8 == 1 ? v1 : 2.0f;",
        ],
        &["float v1 = rcx[0] + rcx[1];", "if (r8 == 1) rcx[2] = v1;"],
        // Two readers, and one beside a call.
        &[
            "float v1 = rcx[0] + rcx[1];",
            "rcx[2] = v1;",
            "rcx[3] = v1;",
        ],
        &["float v1 = rcx[0] + rcx[1];", "rcx[2] = v1 * sub_1000();"],
        &["float v1 = rcx[0] + rcx[1];", "sub_1000(v1, sub_2000());"],
        // Two stores.
        &["float v1 = rcx[0] + rcx[1];", "rcx[2] = rcx[3] = v1;"],
        // A conversion the text does not write.
        &["float v1 = (double)rcx[0] * 0.1;", "rcx[2] = v1;"],
        &["double v1 = rcx[0] * rcx[1];", "frame.slot_30 = v1;"],
        &["float v1 = r8 / 2;", "rcx[2] = v1;"],
        // With a note of its own.
        &["float v1 = rcx[0] + rcx[1]; /* 0x2000 */", "rcx[2] = v1;"],
        // A number, and a name of the program's.
        &["float v1 = 25.0f;", "rcx[2] = v1;"],
        &["float v1 = -1.0f;", "rcx[2] = v1;"],
        &["float speed = rcx[0] + rcx[1];", "rcx[2] = speed;"],
    ] {
        stays(body);
    }
    // Where an exception runs code of the frame.
    let body = ["float v1 = rcx[0] + rcx[1];", "rcx[2] = v1;"];
    assert_eq!(
        folded_behind(&HEAD, &body, true, true, Some(&["void f_pad(void) {", "}"])),
        body
    );
}

/// `frame.pos.x` of an object whose type a header has.
#[test]
fn a_sum_of_an_object_in_the_frame_stands_where_it_is_used() {
    let mut head = HEAD.to_vec();
    head.insert(15, "    struct Vec3 pos;");
    let body = [
        "float v1 = frame.pos.x * rcx[1];",
        "rcx[2] = v1 + frame.pos.y;",
    ];
    assert_eq!(
        folded_in(&head, &body, true),
        ["rcx[2] = frame.pos.x * rcx[1] + frame.pos.y;"]
    );
    // Not of one whose members the text gives another type.
    let body = [
        "float v1 = frame.slot_38 * rcx[1];",
        "rcx[2] = v1 + rcx[3];",
    ];
    assert_eq!(folded_in(&head, &body, true), body);
}

/// `Vec3 pos; pos.x = a[0] + b[0]; pos.y = a[1] + b[1]; use(&pos);`, as MSVC
/// schedules it: nothing knows the frame yet.
#[test]
fn a_store_in_a_frame_nothing_knows_changes_no_other_memory() {
    let mut head = HEAD.to_vec();
    head.insert(15, "    struct Vec3 pos;");
    head.insert(15, "    struct Vec3 end;");
    head.insert(15, "    uint64_t slot_48;");
    let body = [
        "float v1 = rcx[1] + rdx->field_4;",
        "frame.pos.x = rcx[0] + rdx->field_0;",
        "frame.pos.y = v1;",
        "sub_1000(&frame.pos);",
    ];
    let sum = [
        "frame.pos.x = rcx[0] + rdx->field_0;",
        "frame.pos.y = rcx[1] + rdx->field_4;",
        "sub_1000(&frame.pos);",
    ];
    assert_eq!(folded_in(&head, &body, true), sum);
    // A load alone, and one of another object of the frame.
    assert_eq!(
        folded_in(
            &head,
            &[
                "float *v9 = *(float**)(rcx + 2);",
                "float v1 = v9[1];",
                "float v2 = frame.end.x * 2.0f;",
                "frame.pos.x = v9[0];",
                "frame.pos.y = v1 + v2;",
            ],
            true
        ),
        [
            "float *v9 = *(float**)(rcx + 2);",
            "frame.pos.x = v9[0];",
            "frame.pos.y = v9[1] + frame.end.x * 2.0f;",
        ]
    );
    // A part of a function works on the frame of another.
    assert_eq!(folded_in(&head, &body, false), body);
    // Before it, the address goes to a call, a variable or an object, also of
    // another part of the frame, or may do so.
    for first in [
        "sub_1000(&frame.pos);",
        "sub_1000(frame.pos);",
        "sub_1000(frame.slot_40);",
        "rcx[4] = sub_1000(&frame.slot_40);",
        "float *v9 = &frame.end.y;",
        "rdx->field_10 = &frame;",
        "rdx->field_10 = (uint64_t)&frame.slot_40;",
        "float *v9 = frame.end.row;",
        "frame.slot_48 = frame.end.row;",
        "v9 = frame.end.row;",
        "uint64_t v9 = rsp + 0x10;",
        "sub_1000(?);",
        "L_1000:",
    ] {
        let body = [&[first][..], &body].concat();
        assert_eq!(folded_in(&head, &body, true), body);
    }
    // In a loop what stands below runs before it.
    let looped = [
        "while (r8 < 4) {",
        "    float v1 = rcx[1] + rdx->field_4;",
        "    frame.pos.x = rcx[0] + rdx->field_0;",
        "    frame.pos.y = v1;",
        "    rcx = sub_1000(&frame.pos);",
        "}",
    ];
    assert_eq!(folded_in(&head, &looped, true), looped);
    // Of the object it reads another member, which may be the same bytes; the
    // whole of it; and stores elsewhere.
    for between in [
        "frame.end.x = 1.0f;",
        "frame.end.whole = 1.0f;",
        "*(uint64_t*)&frame.pos.x = 2;",
        "rcx[1] = 1.0f;",
        "g_1000 = 1.0f;",
        "*(float*)(rsp + 0x10) = 1.0f;",
    ] {
        let body = [
            "float v1 = rcx[1] * frame.end.x;",
            between,
            "frame.pos.y = v1;",
        ];
        assert_eq!(folded_in(&head, &body, true), body);
    }
}

#[test]
fn an_address_is_looked_for_beside_a_shortened_name() {
    // The end of `v1234` from `f` is inside the `…`.
    assert!(!addressed("f<a…>(v1);", "v1234"));
    assert!(addressed("f<a…>(&v1234);", "v1234"));
    assert!(!addressed("f<a…>(&v1234[2], &v1234->x, v1234);", "v1234"));
}

/// A load that moves down past another one stands in another order than it
/// runs, which a text with an atomic operation says.
#[test]
fn a_load_moved_past_a_load_is_said_beside_an_atomic_operation() {
    let moved = [
        "    float v1 = rdx->field_0;",
        "    float v2 = rdx->field_4;",
        "    rcx[2] = v2 * v2;",
        "    rcx[1] = v1 * 3.0f;",
    ];
    let clause = super::load_order::CLAUSE;
    let said = |body: &[&str]| {
        let mut lines: Vec<String> = HEAD.iter().map(|&line| line.to_owned()).collect();
        lines.extend(body.iter().map(|&line| line.to_owned()));
        lines.push("}".to_owned());
        apply(&mut lines, true, true, false);
        (lines.iter()).filter(|line| line.contains(clause)).count()
    };
    // The store may write `rdx->field_0`: the load stays.
    assert_eq!(said(&moved), 0);
    let moved = [
        "    float v1 = rdx->field_0;",
        "    float v2 = rdx->field_4;",
        "    rcx[1] = v1 * v2 * v2;",
    ];
    let atomic = "    __atomic_fetch_add(&rdx->field_8, 1, __ATOMIC_SEQ_CST);";
    assert!(folded(&moved).contains(&"    rcx[1] = rdx->field_0 * v2 * v2;".to_owned()));
    assert_eq!(said(&moved), 0);
    assert_eq!(said(&[&[atomic], &moved[..]].concat()), 1);
}
