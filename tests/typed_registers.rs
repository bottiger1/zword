//! Local variables in registers under the names a PDB has for them, in the
//! readable view: on `tests/fixtures/typed_registers`, the source beside it.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::Value;

#[path = "common/native_fixtures.rs"]
mod fixtures;

fn zword(store: &Path, args: &[&str]) -> String {
    let output = Command::new(env!("CARGO_BIN_EXE_zword"))
        .env("ZWORD_SYMBOL_PATH", "")
        .args(args)
        .arg("--store")
        .arg(store)
        .output()
        .expect("running zword");
    let stdout = String::from_utf8(output.stdout).unwrap();
    assert!(output.status.success(), "{args:?}: {stdout}");
    stdout
}

struct Library {
    _scratch: fixtures::Scratch,
    dll: String,
    store: PathBuf,
}

/// The library, and a store that has its PDB.
fn library(test: &str) -> Library {
    library_of(test, "registers")
}

fn library_of(test: &str, name: &str) -> Library {
    let scratch = fixtures::Scratch::new(&format!("typed-registers-{test}"));
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/typed_registers");
    let place = |name: &str| {
        let target = scratch.0.join(name);
        std::fs::copy(source.join(name), &target).unwrap();
        target.to_str().unwrap().to_owned()
    };
    let store = scratch.0.join("store");
    let dll = place(&format!("{name}.dll"));
    zword(
        &store,
        &["types-load", &dll, &place(&format!("{name}.pdb"))],
    );
    Library {
        _scratch: scratch,
        dll,
        store,
    }
}

impl Library {
    fn answer(&self, function: &str, more: &[&str]) -> Value {
        let mut args = vec!["decompile", &self.dll, function, "--no-pdb"];
        args.extend(more);
        serde_json::from_str(&zword(&self.store, &args)).unwrap()
    }

    fn text(&self, function: &str) -> String {
        let answer = self.answer(function, &["--readable"]);
        answer["pseudocode"].as_str().unwrap().to_owned()
    }
}

/// Every name of `text`, but members and what stands in comments or strings.
fn names(text: &str) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    for line in text.lines() {
        let line = line.split("//").next().unwrap();
        let mut word = String::new();
        let mut before = ' ';
        for char in line.chars().chain([' ']) {
            if char.is_alphanumeric() || char == '_' || char == '$' {
                word.push(char);
                continue;
            }
            if !word.is_empty() && !matches!(before, '.' | '>') {
                out.insert(word.clone());
            }
            word.clear();
            before = char;
        }
    }
    out
}

fn has(text: &str, lines: &[&str]) {
    for line in lines {
        assert!(
            text.lines().any(|of| of.trim() == *line),
            "no `{line}` in\n{text}"
        );
    }
}

/// None of `names` stands in `text` for a variable.
fn lacks(text: &str, unwanted: &[&str]) {
    let names = names(text);
    for name in unwanted {
        assert!(!names.contains(*name), "`{name}` in\n{text}");
    }
}

/// `at` and `total` of a loop: each is one register all the way, also where
/// the readable view writes its step as `+=`.
#[test]
fn a_variable_has_the_name_of_its_register() {
    let library = library("walked");
    has(
        &library.text("counted"),
        &[
            "struct node *at = head->link;",
            "total = 0;",
            "total += at->value;",
            "at = at->link;",
        ],
    );
    let results = library.text("results");
    has(&results, &["both(low, high);", "sink(owner->value);"]);
    assert!(results.contains(" low = (uint32_t)next(a);"), "{results}");
    assert!(results.contains(" high = (uint32_t)next(b);"), "{results}");
}

/// `use(n + 1); ... n++;` may be one step made at the front of the loop, and
/// what is stepped and used in it, as `total` and `seen` are, looks the same.
#[test]
fn a_step_that_may_be_made_ahead_gives_no_name() {
    let text = library("walked").text("walked");
    has(&text, &["struct node *at = head->link;"]);
    lacks(&text, &["total", "seen"]);
}

/// Five ways of a `switch` set one variable, and the record is not of all of
/// them.
#[test]
fn ways_not_all_of_the_variable_have_no_name() {
    let text = library("cases").text("cases");
    lacks(&text, &["answer"]);
}

/// The record has a variable from the first operand of its value on, or up to
/// where its next value is made for one reader: the register has `p->half` for
/// `rest`, `t->all` for `at`, and `p->link` where `at` is one further.
#[test]
fn a_register_with_half_of_a_step_has_no_name() {
    let library = library("steps");
    lacks(&library.text("adjusted"), &["rest"]);
    lacks(&library.text("looked_up"), &["at"]);
    lacks(&library.text("next_one"), &["at"]);
}

/// Of `cap - used`, less than 0 of which is made 0, the record says `cap`,
/// and of `now - by` it says `old`.
#[test]
fn a_difference_with_a_limit_does_not_have_the_name_of_its_source() {
    let library = library("limits");
    let room = library.text("room");
    assert!(room.contains("? ") && room.contains(" - "), "{room}");
    lacks(&room, &["cap", "used"]);
    lacks(&library.text("health"), &["old"]);
}

/// `report(false, had + 1); int left = p->value;`: the record gives `left`
/// the register `had + 1` is passed in.
#[test]
fn an_argument_does_not_have_the_name_of_the_next_local() {
    let text = library("argument").text("spend");
    assert!(text.contains("p->weight + 1"), "{text}");
    assert!(!text.contains("left = p->weight"), "{text}");
}

/// The one local has its name, the other steps twice and has none: what is
/// known of the one does not rest on the other.
#[test]
fn a_register_two_variables_have_in_turn_names_the_proven_one() {
    let library = library_of("turns", "turns");
    let text = library.text("ahead");
    has(
        &text,
        &["uint64_t total = (uint32_t)count(5);", "show(total);"],
    );
    lacks(&text, &["size"]);
    let text = library.text("either");
    has(
        &text,
        &["uint64_t right = (uint32_t)count(9);", "return right;"],
    );
    lacks(&text, &["left", "last"]);
}

/// Each name says what it is and what it stands for in the stored text.
#[test]
fn the_answer_lists_the_names() {
    let library = library("listed");
    let answer = library.answer("results", &["--readable"]);
    let rows = answer["names"]["debug_info"].as_array().unwrap();
    let listed: BTreeSet<&str> = (rows.iter())
        .map(|row| {
            assert_eq!(row["source"], "debug_info", "{row}");
            assert!(row["was"].as_str().unwrap().starts_with('v'), "{row}");
            row["name"].as_str().unwrap()
        })
        .collect();
    assert_eq!(listed, BTreeSet::from(["low", "high", "owner"]));
    // The default text and the one without names keep the numbers.
    for view in [
        &[][..],
        &["--readable", "--no-names"],
        &["--readable", "--no-types"],
    ] {
        let answer = library.answer("results", view);
        lacks(
            answer["pseudocode"].as_str().unwrap(),
            &["low", "high", "owner"],
        );
    }
}

/// Two variables called `part` and one called `part_2`: every declaration has
/// a name of its own, and `part_2` is the variable of that name.
#[test]
fn two_variables_of_one_name_stay_two() {
    let library = library("scopes");
    let text = library.text("scopes");
    assert!(text.contains(" part_2 = (uint32_t)next(part_9);"), "{text}");
    has(
        &text,
        &[
            "both(part, part_2);",
            "both(part_3, part_2);",
            "return part_2;",
        ],
    );
    let declared: Vec<&str> = text
        .lines()
        .filter_map(|line| line.trim().strip_prefix("uint64_t "))
        .map(|line| line.split(' ').next().unwrap())
        .collect();
    assert!(
        declared.contains(&"part") && declared.contains(&"part_3"),
        "{text}"
    );
    let distinct: BTreeSet<&&str> = declared.iter().collect();
    assert_eq!(distinct.len(), declared.len(), "{text}");
}

/// A variable of a block with the parameter's name: `depth` is the parameter.
#[test]
fn a_parameter_keeps_its_name_to_itself() {
    let text = library("shadowed").text("shadowed");
    has(&text, &["sink(depth);", "both(outer, depth);"]);
    assert!(text.contains(" = (uint32_t)next(5);"), "{text}");
    assert!(!text.contains("depth = "), "{text}");
}

/// Names of the source that mean something else in the text: macros of the
/// platform's headers, a function called here, a global, a type, what the
/// decompiler numbers its own variables by, and what C has no letters for.
#[test]
fn a_name_the_text_cannot_say_is_not_shown() {
    let library = library("refused");
    let refused = library.text("refused");
    lacks(&refused, &["min", "$cost"]);
    for number in 1..=6 {
        assert!(
            refused.contains(&format!(" v{number} = next(")),
            "{refused}"
        );
    }
    has(
        &refused,
        &["both(v1, v2);", "both(v3, v4);", "both(v5, v6);"],
    );
    assert!(refused.contains("limit = step(v7);"), "{refused}");
    let too = library.text("refused_too");
    lacks(&too, &["sub_10", "frame", "stack_28"]);
    has(&too, &["both(v1, v2);", "both(v3, v4);", "both(v5, v4);"]);
}

/// `turn` counts up in the source and its register down; both values of
/// `was` are read after the second is made, and it is given a third; the
/// unrolled loop has two sums for one `sum`.
#[test]
fn what_is_not_the_variable_alone_has_no_name() {
    let library = library("kept");
    lacks(&library.text("rounds"), &["turn"]);
    lacks(&library.text("kept"), &["was"]);
    lacks(&library.text("adds"), &["sum"]);
}

/// The record of the PDB is wrong in each of these: two arms of a `switch`
/// have one end, whose variable it calls `first` for both; it gives the
/// register of `before` to `changing`, which lives in memory; and it calls
/// `partial` what still lacks a term of the sum.
#[test]
fn a_record_that_may_be_wrong_names_nothing() {
    let library = library("records");
    let arms = library.text("arms");
    lacks(&arms, &["first", "second"]);
    assert!(arms.contains(" third = step(p->half);"), "{arms}");
    lacks(&library.text("aliased"), &["changing"]);
    lacks(&library.text("sums"), &["partial"]);
    let less = library.text("less");
    lacks(&less, &["near_by"]);
    assert!(less.contains(" old = next(a);"), "{less}");
}

/// The register of a loop's `turn` is stepped before the last rounds of the
/// loop inside it have read the older value, and the PDB gives the register
/// of the low byte of `whole` to `whole`.
#[test]
fn a_register_that_holds_another_value_of_the_variable_names_nothing() {
    let library = library("ahead");
    lacks(&library.text("ahead"), &["turn"]);
    let bytes = library.text("bytes");
    lacks(&bytes, &["whole", "low"]);
    assert!(bytes.contains(" = (uint8_t)v1;"), "{bytes}");
}

/// `chosen = &all[i]` is one instruction, of which the variable has the
/// product alone where the text reads `all + v1`.
#[test]
fn a_part_of_what_an_instruction_computes_has_no_name() {
    let text = library("picked").text("picked");
    assert!(text.contains(" & 3) * 0x18;"), "{text}");
    assert!(text.contains("last_node((uint64_t)all + v1);"), "{text}");
    lacks(&text, &["chosen"]);
}

/// The variable of the text has a part of what the record's register holds,
/// or a step before or after it: no name says which.
#[test]
fn a_value_that_is_not_the_whole_of_the_variable_has_no_name() {
    let library = library("whole");
    // An address, and the sum of what is read there.
    let sum = library.text("sum_of_two");
    assert!(!sum.contains("*tot") && !sum.contains("tot_2"), "{sum}");
    // Three functions whose record is wrong at some place.
    let greatest = library.text("greatest");
    lacks(&greatest, &["best", "cur"]);
    lacks(&library.text("alike"), &["id", "one", "two"]);
    lacks(&library.text("mixed"), &["key"]);
    // `big` is all 64 bits.
    let halves = library.text("halves");
    has(&halves, &["uint64_t big = wide(a);", "sink_long(big);"]);
    lacks(&halves, &["big_2", "part"]);
    // The register of the parameter, which it still is.
    lacks(&library.text("stepped"), &["old"]);
}

/// `part` and `seen` of a function inlined into `inlined`, which has a `seen`
/// of its own.
#[test]
fn a_variable_of_an_inlined_function_has_no_name() {
    let text = library("inlined").text("inlined");
    lacks(&text, &["part"]);
    assert!(text.contains(" seen = (uint32_t)next(a);"), "{text}");
    has(&text, &["both(seen, other);", "return other;"]);
    // The next call takes `seen`, and its result is the inlined `part`.
    has(
        &text,
        &["uint32_t v2 = next(seen);", "uint32_t v3 = next(v2);"],
    );
}

/// The user's name wins, and a variable the PDB calls the same keeps its
/// number.
#[test]
fn a_name_of_the_user_wins() {
    let library = library("user");
    let was = |name: &str| {
        let answer = library.answer("results", &["--readable"]);
        let rows = answer["names"]["debug_info"].as_array().unwrap().clone();
        let row = rows.iter().find(|row| row["name"] == name);
        row.unwrap()["was"].as_str().unwrap().to_owned()
    };
    let address = library.answer("results", &[])["address"].clone();
    let name = |variable: &str, name: &str| {
        zword(
            &library.store,
            &[
                "annotate",
                &library.dll,
                "--kind",
                "variable_name",
                "--address",
                address.as_str().unwrap(),
                "--variable",
                variable,
                "--value",
                name,
            ],
        );
    };
    let low = was("low");
    let high = was("high");
    name(&low, "first");
    let text = library.text("results");
    has(&text, &["both(first, high);"]);
    lacks(&text, &["low"]);
    // `high` is now the user's name of what the PDB calls `low`.
    name(&low, "high");
    let text = library.text("results");
    has(&text, &[&format!("both(high, {high});")]);
}

/// The rows of an export have the text a single answer has.
#[test]
fn an_export_has_the_same_names() {
    let library = library("export");
    let mut rows = Vec::new();
    for workers in ["1", "4"] {
        let out = library.store.with_extension(format!("{workers}.tsv"));
        zword(
            &library.store,
            &[
                "sweep-export",
                &library.dll,
                "--readable",
                "--workers",
                workers,
                "--output",
                out.to_str().unwrap(),
            ],
        );
        let mut texts = String::new();
        for row in std::fs::read_to_string(out).unwrap().lines() {
            use base64::Engine;
            let text = row.split('\t').nth(2).unwrap_or_default();
            let text = base64::engine::general_purpose::STANDARD.decode(text);
            texts += &String::from_utf8(text.unwrap()).unwrap();
            texts.push('\n');
        }
        rows.push(texts);
    }
    assert_eq!(rows[0], rows[1]);
    for line in [
        "total += at->value;",
        "both(low, high);",
        "both(part_3, part_2);",
        "both(outer, depth);",
    ] {
        assert!(rows[0].contains(line), "{line}");
    }
}

/// The members of a structure the text defines itself are no variables, though
/// the function has one local alone: its counter.
#[test]
fn the_members_of_a_structure_keep_their_names() {
    let library = library("members");
    let text = library.text("polled");
    let (definition, body) = text.split_once("\n};\n").expect("a structure");
    for (member, offset) in [("field_0", 0), ("field_20", 0x20), ("field_38", 0x38)] {
        assert!(
            definition.contains(&format!(" {member};")),
            "{offset}: {text}"
        );
        assert!(body.contains(&format!("->{member} ")), "{offset}: {text}");
    }
    assert!(!names(definition).contains("round"), "{text}");
    assert!(body.contains("for (round = 1; "), "{text}");
    let rows = library.answer("polled", &["--readable"])["names"]["debug_info"].clone();
    let named: Vec<&str> = (rows.as_array().unwrap().iter())
        .map(|row| row["name"].as_str().unwrap())
        .collect();
    assert_eq!(named, ["round"]);
}

/// A namespace or a static function called `v2` or `v1` is not the variable
/// the text gives that number.
#[test]
fn a_qualified_name_keeps_the_numbers_in_it() {
    let text = library("versions").text("versions");
    has(
        &text,
        &[
            "extern int lib::v2::total;",
            "sink(lib::v2::len(height));",
            "sink(v1::size(width));",
            "sink(Of<lib::v2::Box>::v1(height));",
            "sink(width);",
            "sink(height);",
            "return height;",
        ],
    );
}

/// `share` is in the lowest single of an XMM register, whose number the
/// reader did not know: `rest` had no name either.
#[test]
fn a_float_in_part_of_a_register_does_not_cost_the_others_their_names() {
    let text = library("single").text("shared");
    assert!(text.contains("rest = "), "{text}");
    assert!(text.contains("sink(rest);"), "{text}");
    assert!(text.contains("return rest;"), "{text}");
}

/// Of four floats held over calls two are in the lowest singles of XMM8 and
/// XMM9, whose numbers the reader did not know: nothing had a name.
#[test]
fn floats_in_parts_of_xmm8_and_xmm9_do_not_cost_the_others_their_names() {
    let text = library("four").text("four");
    has(&text, &["sink(rest);", "return rest;"]);
    for line in ["float one = part_of(", " rest = ", " * one"] {
        assert!(text.contains(line), "no `{line}` in\n{text}");
    }
}
