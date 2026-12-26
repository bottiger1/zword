//! A test that the ways to it have settled, given by its instruction bytes,
//! and such as one way leaves open.

use crate::decompile::emit::tests::check_traces;
use crate::decompile::profile;
use crate::decompile::x87_remainder::tests::{Run, graph, run_graph_with};

fn run_graph(graph: &crate::analysis::FunctionGraph) -> Run {
    run_graph_with(graph, profile::current())
}

const JE: u8 = 0x74;
const JLE: u8 = 0x7e;
const JG: u8 = 0x7f;
const JB: u8 = 0x72;
const JA: u8 = 0x77;

/// ```text
///       FIRST             ; two bytes
///       jCC L
///       mov [rsi], 1
///       SECOND            ; three bytes
///       jCC L
/// copy: mov [rsi+4], 2
///       jmp done
/// L:    test edi, edi
///       jg copy
/// done: ret
/// ```
fn text(first: ([u8; 2], u8), second: ([u8; 3], u8)) -> String {
    let run = run_graph(&graph(&[
        (&[&first.0, &[first.1, 0x14]], &[1, 3]),
        (
            &[&[0xc7, 0x06, 1, 0, 0, 0], &second.0, &[second.1, 0x09]],
            &[2, 3],
        ),
        (&[&[0xc7, 0x46, 4, 2, 0, 0, 0], &[0xeb, 4]], &[4]),
        (&[&[0x85, 0xff], &[JG, 0xf3]], &[4, 2]),
        (&[&[0xc3]], &[]),
    ]));
    // Whatever the text is, it computes what the instructions do.
    assert!(check_traces("settled", &run.ir, &run.output) > 0);
    run.text()
}

/// How many tests the text makes.
fn tests(text: &str) -> usize {
    ["if (", "&&", "||", " ? ", "while ("]
        .iter()
        .map(|form| text.matches(form).count())
        .sum()
}

const TEST_EDI: [u8; 2] = [0x85, 0xff];
const TEST_EDX: [u8; 2] = [0x85, 0xd2];
/// `cmp edi, N`.
fn against(number: u8) -> [u8; 3] {
    [0x83, 0xff, number]
}

#[test]
fn a_test_every_way_has_settled_goes() {
    // `n == 0` and `n <= 0`, or `n < 0` as `n <= -1`: never above 0.
    // After `n <= 0` the second test is settled too.
    for (first, second, left) in [
        ((TEST_EDI, JE), (against(0), JLE), 2),
        ((TEST_EDI, JLE), (against(0), JLE), 1),
        ((TEST_EDI, JE), (against(0xff), JLE), 2),
    ] {
        let text = text(first, second);
        assert_eq!(tests(&text), left, "{text}");
        assert!(!text.contains("goto"), "{text}");
    }
}

#[test]
fn a_test_one_way_leaves_open_stays() {
    // `n <= 1` has 1, `n < 5` without a sign too, and `m == 0` says
    // nothing of `n`.
    for (first, second) in [
        ((TEST_EDI, JE), (against(1), JLE)),
        ((TEST_EDI, JE), (against(5), JB)),
        ((TEST_EDX, JE), (against(0), JLE)),
    ] {
        let text = text(first, second);
        assert!(tests(&text) >= 3, "{text}");
    }
}

/// The number a loop has left is another one each time round.
#[test]
fn a_loop_that_counts_down_ends() {
    // test edi, edi; jle done; loop: add [rsi], edi; dec edi;
    // test edi, edi; jg loop; done: ret
    let run = run_graph(&graph(&[
        (&[&TEST_EDI, &[JLE, 0x08]], &[1, 2]),
        (
            &[&[0x01, 0x3e], &[0xff, 0xcf], &TEST_EDI, &[JG, 0xf8]],
            &[2, 1],
        ),
        (&[&[0xc3]], &[]),
    ]));
    assert!(check_traces("counted", &run.ir, &run.output) > 0);
    assert!(run.text().contains("while ("), "{}", run.text());
}

/// ```text
///       mov eax, [rdi]
///       test eax, eax
///       jCC L
///       BETWEEN
///       test eax, eax
///       jle L
/// copy: mov [rsi+4], 2
///       jmp done
/// L:    AGAIN
///       test eax, eax
///       jg copy
/// done: ret
/// ```
fn loaded(between: &[u8], again: &[u8]) -> String {
    let (b, a) = (between.len() as u8, again.len() as u8);
    let jump = [JG, 0xf3 - a];
    let mut last: Vec<&[u8]> = vec![&TEST_EAX, &jump];
    if !again.is_empty() {
        last.insert(0, again);
    }
    let run = run_graph(&graph(&[
        (&[&[0x8b, 0x07], &TEST_EAX, &[JE, 13 + b]], &[1, 3]),
        (&[between, &TEST_EAX, &[JLE, 9]], &[2, 3]),
        (&[&[0xc7, 0x46, 4, 2, 0, 0, 0], &[0xeb, 4 + a]], &[4]),
        (&last, &[4, 2]),
        (&[&[0xc3]], &[]),
    ]));
    assert!(check_traces("loaded", &run.ir, &run.output) > 0);
    run.text()
}

const TEST_EAX: [u8; 2] = [0x85, 0xc0];

#[test]
fn a_number_loaded_again_is_another_one() {
    let store: &[u8] = &[0xc7, 0x06, 1, 0, 0, 0];
    let once = loaded(store, &[]);
    assert_eq!(tests(&once), 2, "{once}");
    // `mov eax, [rdi]` after a store that may have written it.
    let twice = loaded(store, &[0x8b, 0x07]);
    assert!(tests(&twice) >= 3, "{twice}");
}

/// ```text
///       mov eax, [rdx]
///       test edi, edi
///       jle L
///       mov [rsi], 1
///       ret
/// L:    test edi, edi     ; never above 0 here
///       jg M
///       ret
/// M:    mov [rsi], eax    ; the only reader of [rdx]
///       ret
/// ```
#[test]
fn a_load_the_settled_side_alone_reads_stays() {
    let run = run_graph(&graph(&[
        (&[&[0x8b, 0x02], &TEST_EDI, &[JLE, 7]], &[1, 2]),
        (&[&[0xc7, 0x06, 1, 0, 0, 0], &[0xc3]], &[]),
        (&[&TEST_EDI, &[JG, 1]], &[3, 4]),
        (&[&[0xc3]], &[]),
        (&[&[0x89, 0x06], &[0xc3]], &[]),
    ]));
    assert!(check_traces("unread", &run.ir, &run.output) > 0);
    assert!(run.text().contains("rdx"), "{}", run.text());
}

/// ```text
///       cmp edi, 2
///       ja done
///       cmp edi, 5          ; edi is at most 2 here
///       je other
///       cmp edi, 1
///       je one
///       mov [rsi], 3 ; ret
/// one:  mov [rsi], 1 ; ret
/// other: mov [rsi], 4 ; ret
/// done: ret
/// ```
///
/// The second test is one of a row: `case 5` and `case 1`.
#[test]
fn a_test_in_a_row_of_cases_stays() {
    let store = |number: u8| [0xc7, 0x06, number, 0, 0, 0];
    let run = run_graph(&graph(&[
        (&[&against(2), &[JA, 31]], &[1, 6]),
        (&[&against(5), &[JE, 19]], &[2, 5]),
        (&[&against(1), &[JE, 7]], &[3, 4]),
        (&[&store(3), &[0xc3]], &[]),
        (&[&store(1), &[0xc3]], &[]),
        (&[&store(4), &[0xc3]], &[]),
        (&[&[0xc3]], &[]),
    ]));
    assert!(check_traces("row", &run.ir, &run.output) > 0);
    assert!(run.text().contains("= 4;"), "{}", run.text());
}
