use std::io::{self, Write};

use anyhow::{Context, Result, ensure};
use serde::Serialize;
use serde_json::{Value, json};
use zword::onecall::shown_lines::ShownLines;

const FOLLOW_NEXT: &str = "Follow next_call to read the remaining lines.";

#[derive(Default)]
struct ByteCount(usize);

impl Write for ByteCount {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0 += bytes.len();
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

fn json_bytes(value: &(impl Serialize + ?Sized)) -> Result<usize> {
    let mut size = ByteCount::default();
    serde_json::to_writer(&mut size, value)?;
    Ok(size.0)
}

fn ordinal(value: &Value) -> Option<usize> {
    value
        .as_u64()
        .and_then(|offset| usize::try_from(offset).ok())
}

fn cursor(call: &mut Value, from: usize, to: usize, budget: usize) -> Result<()> {
    let arguments = call
        .get_mut("arguments")
        .and_then(Value::as_object_mut)
        .context("decompile continuation must have arguments")?;
    if to > from {
        for name in [
            "instruction_limit",
            "instruction_address",
            "instruction_before",
            "immediates",
        ] {
            arguments.remove(name);
        }
    }
    arguments.insert("offset".into(), json!(to));
    arguments.insert("max_reply_bytes".into(), json!(budget));
    Ok(())
}

fn set_clipped(value: &mut Value, offset: usize, kept: usize, budget: usize) -> Result<()> {
    let next = offset
        .checked_add(kept)
        .context("decompile offset overflow")?;
    value["next_offset"] = json!(next);
    cursor(&mut value["next_call"], offset, next, budget)?;
    value["complete_text"] = json!(false);
    if value.get("lines_returned").is_some() {
        value["lines_returned"] = json!(kept);
    }
    if value.get("next").is_some() {
        value["next"] = json!(FOLLOW_NEXT);
    }
    Ok(())
}

fn retry_reply(
    value: &Value,
    mut continuation: Value,
    offset: usize,
    budget: usize,
    bytes_needed: Option<usize>,
) -> Result<Value> {
    // The retry asks for the bytes it needs.
    let asked = bytes_needed.filter(|&bytes| bytes <= super::page_budget::MAX_REPLY_BYTES);
    cursor(&mut continuation, offset, offset, asked.unwrap_or(budget))?;
    let mut retry = json!({
        "status": "partial",
        "error": "reply_budget_too_small",
        "offset": offset,
        "retry_offset": offset,
        "complete_text": false,
        "max_reply_bytes": budget,
        "retry": continuation,
    });
    for name in ["binary_id", "address"] {
        if let Some(field) = value
            .get(name)
            .or_else(|| retry["retry"]["arguments"].get(name))
        {
            retry[name] = field.clone();
        }
    }
    for name in ["untrusted_text", "store_provenance"] {
        if let Some(label) = value.get(name) {
            retry[name] = label.clone();
        }
    }
    if let Some(pin) = value["decompilation"].get("artifact_id") {
        retry["decompilation"]["artifact_id"] = pin.clone();
    }
    if let Some(pin) = value["decompilation"].get("graph_artifact_id") {
        retry["decompilation"]["graph_artifact_id"] = pin.clone();
    }
    if let Some(pin) = value["graph"].get("artifact_id") {
        retry["graph"]["artifact_id"] = pin.clone();
    }
    if let Some(required) = bytes_needed {
        retry["required_bytes"] = json!(required);
        retry["message"] = json!(if required <= super::page_budget::MAX_REPLY_BYTES {
            "Raise max_reply_bytes to at least required_bytes and retry this offset."
        } else {
            "This record exceeds the MCP reply limit. Read the same pinned artifact and offset with the Zword CLI."
        });
    } else {
        retry["retry"]["arguments"]["compact_evidence"] = json!(true);
        retry["message"] =
            json!("Retry with compact_evidence true to preserve multiline record boundaries.");
    }
    if json_bytes(&retry)? > budget {
        retry
            .as_object_mut()
            .context("expected retry object")?
            .remove("retry");
    }
    Ok(retry)
}

fn digits(value: usize) -> usize {
    (1 + value.checked_ilog10().unwrap_or(0)) as usize
}

fn required_for_retry(bytes: usize, budget: usize, budget_in_reply: bool) -> usize {
    if !budget_in_reply {
        return bytes;
    }
    let fixed_bytes = bytes - digits(budget);
    let mut minimum = bytes;
    loop {
        let adjusted = fixed_bytes + digits(minimum);
        if adjusted == minimum {
            return minimum;
        }
        minimum = adjusted;
    }
}

struct Prefix {
    /// Lines of the page read with the ones kept.
    count: usize,
    /// Rows of evidence, or lines of text, kept.
    shown: usize,
    text_end: usize,
    first_required: usize,
}

/// The longest prefix that fits, from the bytes and the end of each line and
/// the page's lines read up to it, zero where the text is not cut after it.
fn fitting_prefix(
    costs: impl Iterator<Item = Result<(usize, usize, usize)>>,
    offset: usize,
    empty_size: usize,
    has_lines_returned: bool,
    budget: usize,
) -> Result<Prefix> {
    let first = offset.checked_add(1).context("decompile offset overflow")?;
    let mut prefix = Prefix {
        count: 0,
        shown: 0,
        text_end: 0,
        first_required: 0,
    };
    let mut cumulative = 0;
    for (index, cost) in costs.enumerate() {
        let (encoded, end, count) = cost?;
        cumulative += encoded;
        if count == 0 {
            continue;
        }
        let next = offset
            .checked_add(count)
            .context("decompile offset overflow")?;
        let cursor_extra = 2 * (digits(next) - digits(first));
        let count_extra = usize::from(has_lines_returned) * (digits(count) - 1);
        let required = empty_size + cumulative + cursor_extra + count_extra;
        if prefix.first_required == 0 {
            prefix.first_required = required;
        }
        if required > budget {
            break;
        }
        prefix.count = count;
        prefix.shown = index + 1;
        prefix.text_end = end;
    }
    Ok(prefix)
}

/// The lists of a decompile answer's `types` and `classes`: the object, the
/// path to one below it, and the list.
const WHOLE_LISTS: [(&str, &str, &str); 13] = [
    ("types", "", "substitutions"),
    ("types", "", "propagated"),
    ("types", "", "types_used"),
    ("types", "", "frame_variables"),
    ("classes", "", "virtual_calls"),
    ("classes", "", "vtables"),
    ("classes", "", "type_descriptors"),
    ("classes", "", "unresolved"),
    ("classes", "fields", "definition"),
    ("classes", "fields", "guessed"),
    ("classes", "fields", "kept_stated_types"),
    ("classes", "fields", "known_layouts"),
    ("classes", "fields", "loaded_types_not_used"),
];

/// Leaves the lists of `types` and `classes` out of every page but the first,
/// and out of a first one that does not fit `budget` where the two take more
/// than half of it: the count of each stays, and where the list is. They tell
/// of the whole function, the same on each page.
pub(super) fn list_whole_once(value: &mut Value, offset: usize, budget: usize) -> Result<()> {
    if offset == 0 && json_bytes(value)? <= budget {
        return Ok(());
    }
    let mut bytes = 0;
    for key in ["types", "classes"] {
        if let Some(object) = value.get(key) {
            bytes += json_bytes(object)?;
        }
    }
    let large = bytes > budget / 2;
    if offset == 0 && !large {
        return Ok(());
    }
    for key in ["types", "classes"] {
        let Some(object) = value.get_mut(key).and_then(Value::as_object_mut) else {
            continue;
        };
        let mut counts = serde_json::Map::new();
        for (_, below, name) in WHOLE_LISTS.iter().filter(|(of, ..)| *of == key) {
            let holder = if below.is_empty() {
                Some(&mut *object)
            } else {
                object.get_mut(*below).and_then(Value::as_object_mut)
            };
            let Some(holder) = holder else {
                continue;
            };
            let count = match holder.get(*name) {
                Some(Value::Array(rows)) if rows.is_empty() => continue,
                Some(Value::Array(rows)) => json!(rows.len()),
                Some(Value::Object(rows)) => match rows.get("count") {
                    Some(count) => count.clone(),
                    None => json!(rows.len()),
                },
                _ => continue,
            };
            holder.remove(*name);
            let path = match *below {
                "" => (*name).to_owned(),
                below => format!("{below}.{name}"),
            };
            counts.insert(path, count);
        }
        if counts.is_empty() {
            continue;
        }
        // The first counts each place; its list has a row for each kind.
        if key == "types"
            && let Some(count) = object.remove("substitution_count")
        {
            counts.insert("substitutions".into(), count);
        }
        if counts.contains_key("unresolved") {
            object.remove("unresolved_note");
        }
        object.insert("not_listed".into(), Value::Object(counts));
        object.insert(
            "lists".into(),
            json!(if large {
                format!(
                    "detail full has them: types and classes take {bytes} bytes, more than half \
                     of this reply (raise max_reply_bytes for them)"
                )
            } else {
                "the page of offset 0 has them, and any page with detail full".to_owned()
            }),
        );
        // The note of a layer still preparing says that it is left out.
        if offset != 0 && object.get("status") != Some(&json!("preparing")) {
            object.remove("note");
            if let Some(fields) = object.get_mut("fields").and_then(Value::as_object_mut) {
                fields.remove("note");
            }
        }
    }
    Ok(())
}

/// Cuts a reply over `budget` after a line of the function. `shown` says which
/// lines of the text are none: they are kept with the next one that is, and
/// do not count in the offsets.
pub(super) fn fit_decompile_reply(
    mut value: Value,
    offset: usize,
    budget: usize,
    continuation: Value,
    shown: Option<&ShownLines>,
) -> Result<Value> {
    let next_offset = ordinal(&value["next_offset"]);
    if let Some(next) = next_offset {
        ensure!(
            next > offset,
            "decompile continuation does not advance at offset {offset}"
        );
        value["next_call"] = continuation.clone();
        cursor(&mut value["next_call"], offset, next, budget)?;
    }

    let original_bytes = json_bytes(&value)?;
    if original_bytes <= budget {
        return Ok(value);
    }

    let original_required = required_for_retry(original_bytes, budget, next_offset.is_some());
    let key = if value["lines"].is_array() {
        "lines"
    } else if value["pseudocode"].is_string() {
        "pseudocode"
    } else {
        return retry_reply(
            &value,
            continuation,
            offset,
            budget,
            Some(original_required),
        );
    };
    let body = value[key].take();
    let (row_count, read) = if let Some(rows) = body.as_array() {
        (rows.len(), Vec::new())
    } else {
        let text = body.as_str().context("decompile pseudocode must be text")?;
        let displayed = text.bytes().filter(|&byte| byte == b'\n').count();
        let expected = ordinal(&value["lines_returned"])
            .or_else(|| ordinal(&value["next_offset"]).and_then(|end| end.checked_sub(offset)))
            .or_else(|| {
                ordinal(&value["decompilation"]["line_count"])
                    .and_then(|end| end.checked_sub(offset))
            });
        let read = match shown {
            Some(shown) => shown.read(displayed, expected).map(<[usize]>::to_vec),
            None => expected
                .is_none_or(|count| count == displayed)
                .then(|| (1..=displayed).collect()),
        };
        match read {
            Some(read) if text.is_empty() || text.ends_with('\n') => (displayed, read),
            // Which lines a cut would leave to the next page is not known.
            _ => {
                let required = Some(original_required)
                    .filter(|&bytes| bytes <= super::page_budget::MAX_REPLY_BYTES);
                return retry_reply(&value, continuation, offset, budget, required);
            }
        }
    };
    if row_count <= 1 {
        return retry_reply(
            &value,
            continuation,
            offset,
            budget,
            Some(original_required),
        );
    }

    value[key] = if key == "lines" { json!([]) } else { json!("") };
    value["next_call"] = continuation.clone();
    set_clipped(&mut value, offset, 1, budget)?;
    let empty_size = json_bytes(&value)?;
    let has_lines_returned = value.get("lines_returned").is_some();

    let (prefix, body) = match body {
        Value::Array(mut rows) => {
            let costs = rows
                .iter()
                .take(row_count - 1)
                .enumerate()
                .map(|(index, row)| Ok((json_bytes(row)? + usize::from(index != 0), 0, index + 1)));
            let prefix = fitting_prefix(costs, offset, empty_size, has_lines_returned, budget)?;
            rows.truncate(prefix.shown);
            (prefix, Value::Array(rows))
        }
        Value::String(mut text) => {
            let costs =
                text.split_inclusive('\n')
                    .zip(read.windows(2))
                    .scan(0, |end, (line, read)| {
                        *end += line.len();
                        let count = if read[0] < read[1] { read[0] } else { 0 };
                        Some(json_bytes(line).map(|size| (size - 2, *end, count)))
                    });
            let prefix = fitting_prefix(costs, offset, empty_size, has_lines_returned, budget)?;
            text.truncate(prefix.text_end);
            (prefix, Value::String(text))
        }
        _ => unreachable!("decompile page must have evidence lines or text"),
    };
    if prefix.count == 0 {
        let required = match prefix.first_required {
            0 => original_required,
            first => original_required.min(required_for_retry(first, budget, true)),
        };
        return retry_reply(&value, continuation, offset, budget, Some(required));
    }

    value[key] = body;
    set_clipped(&mut value, offset, prefix.count, budget)?;
    debug_assert!(json_bytes(&value).is_ok_and(|bytes| bytes <= budget));
    Ok(value)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_lists_of_the_whole_function_come_once() {
        let mut whole = json!({
            "pseudocode": "a\n".repeat(400),
            "types": {
                "applied": true, "note": "n", "substitution_count": 9,
                "substitutions": [{"shown": "int", "was": "uint32_t"}, {"shown": "p"}],
                "propagated": {"count": 3, "variables": [1, 2]},
                "frame_variables": {"here": "struct place here"},
            },
        });
        let bytes = json_bytes(&whole["types"]).unwrap();
        let listed = |offset, budget| {
            let mut value = whole.clone();
            list_whole_once(&mut value, offset, budget).unwrap();
            value["types"].clone()
        };
        assert_eq!(listed(0, 2 * bytes), whole["types"]);
        let counts = json!({"substitutions": 9, "propagated": 3, "frame_variables": 1});
        let later = listed(7, 2 * bytes);
        assert_eq!(
            later,
            json!({
                "applied": true, "not_listed": counts,
                "lists": "the page of offset 0 has them, and any page with detail full",
            })
        );
        // More than half of the reply: the first page has none either.
        for offset in [0, 7] {
            let large = listed(offset, 2 * bytes - 2);
            assert_eq!(large["not_listed"], counts);
            assert!(large["lists"].as_str().unwrap().starts_with("detail full"));
            assert_eq!(large.get("note").is_some(), offset == 0);
        }
        // But where the reply has room for all of it.
        whole["pseudocode"] = json!("a\n");
        let fits = json_bytes(&whole).unwrap();
        assert!(bytes > fits / 2);
        let mut value = whole.clone();
        list_whole_once(&mut value, 0, fits).unwrap();
        assert_eq!(value, whole);
        // The same for the classes; an empty list stays, and what is no list.
        let classes = json!({
            "applied": true, "note": "n", "substitutions": 4, "this_line": "// this: A",
            "virtual_calls": [], "vtables": [{"name": "A::vftable"}, {"name": "B::vftable"}],
            "unresolved": [{"slot": 1}], "unresolved_note": "u",
            "signature": {"symbol": "f(int)"},
            "fields": {"struct": "Class_A", "note": "n", "definition": ["struct Class_A {", "};"]},
        });
        let both = json!({"pseudocode": "a\n".repeat(400), "types": whole["types"].clone(),
            "classes": classes});
        let sum = bytes + json_bytes(&classes).unwrap();
        let listed = |offset, budget| {
            let mut value = both.clone();
            list_whole_once(&mut value, offset, budget).unwrap();
            value
        };
        assert_eq!(listed(0, 2 * sum), both);
        let later = listed(7, 2 * sum);
        let where_ = "the page of offset 0 has them, and any page with detail full";
        assert_eq!(
            later["classes"],
            json!({
                "applied": true, "substitutions": 4, "this_line": "// this: A",
                "virtual_calls": [], "signature": {"symbol": "f(int)"},
                "fields": {"struct": "Class_A"},
                "not_listed": {"vtables": 2, "unresolved": 1, "fields.definition": 2},
                "lists": where_,
            })
        );
        assert_eq!(later["types"]["lists"], where_);
        let mut waits = both.clone();
        waits["classes"]["status"] = json!("preparing");
        list_whole_once(&mut waits, 7, 2 * sum).unwrap();
        assert_eq!(waits["classes"]["note"], "n");
        // Neither takes half alone, both together do.
        let first = listed(0, 2 * sum - 2);
        for key in ["types", "classes"] {
            assert!(first[key]["not_listed"].is_object(), "{first}");
            assert_eq!(first[key]["note"], "n");
        }
        let mut plain = json!({"types": {"applied": false}});
        list_whole_once(&mut plain, 7, 9).unwrap();
        assert_eq!(plain, json!({"types": {"applied": false}}));
    }

    fn continuation() -> Value {
        json!({
            "tool": "decompile",
            "arguments": {
                "binary_id": "d".repeat(64),
                "address": "0x1000",
                "detail": "full",
                "types": false,
                "annotations": false,
                "classes": false,
                "with_evidence": true,
                "max_bytes": 32768,
                "instruction_limit": 32,
                "instruction_address": "0x1010",
                "instruction_before": 8,
                "immediates": true,
            },
        })
    }

    #[test]
    fn fits_exact_json_text_and_advances_over_whole_lines() -> Result<()> {
        let first = format!("{}\n", "α \\\"\t".repeat(120));
        let text = format!("{first}{}\n{}\n", "b".repeat(1300), "c".repeat(1200));
        let value = json!({
            "status": "complete",
            "offset": 9,
            "complete_text": true,
            "lines_returned": 3,
            "next_offset": null,
            "next": "This is the whole function.",
            "pseudocode": text,
            "decompilation": {"line_count": 12, "artifact_id": "f".repeat(64)},
        });
        let mut expected = value.clone();
        expected["pseudocode"] = json!(first);
        expected["next_call"] = continuation();
        set_clipped(&mut expected, 9, 1, 2000)?;
        let first_budget = json_bytes(&expected)?;
        let mut exact_budget = first_budget;
        set_clipped(&mut expected, 9, 1, exact_budget)?;
        exact_budget = json_bytes(&expected)?;
        set_clipped(&mut expected, 9, 1, exact_budget)?;
        let fitted = fit_decompile_reply(value.clone(), 9, exact_budget, continuation(), None)?;
        assert_eq!(fitted, expected);
        assert_eq!(json_bytes(&fitted)?, exact_budget);
        assert_eq!(fitted["next_offset"], 10);
        assert_eq!(
            fitted["next_call"]["arguments"]["max_reply_bytes"],
            exact_budget
        );
        assert_eq!(fitted["decompilation"]["artifact_id"], "f".repeat(64));
        let retry = fit_decompile_reply(value, 9, exact_budget - 1, continuation(), None)?;
        assert_eq!(retry["retry"]["arguments"]["offset"], 9);
        assert_eq!(retry["required_bytes"], exact_budget);
        assert!(retry.get("next_offset").is_none());
        Ok(())
    }

    #[test]
    fn evidence_keeps_whole_rows_and_uncut_cursor_gains_request_options() -> Result<()> {
        let rows = vec![
            json!({"text": "head", "source": {"address": "0x1000", "bytes": "c3"}}),
            json!({"text": "α\t".repeat(1000), "annotated_text": "\\\"".repeat(200)}),
        ];
        let value = json!({
            "status": "partial",
            "offset": 99,
            "lines": rows,
            "next_offset": 101,
            "next_call": {"tool": "decompile", "arguments": {"offset": 100}},
            "decompilation": {"line_count": 400, "artifact_id": "a".repeat(64)},
        });
        let small = fit_decompile_reply(value.clone(), 99, 1024, continuation(), None)?;
        assert_eq!(small["lines"], json!([value["lines"][0]]));
        assert!(small.get("lines_returned").is_none());
        assert_eq!(small["next_offset"], 100);
        assert_eq!(small["next_call"]["arguments"]["offset"], 100);
        assert_eq!(small["next_call"]["arguments"]["annotations"], false);
        assert_eq!(small["next_call"]["arguments"]["detail"], "full");
        let full = fit_decompile_reply(value.clone(), 99, 16384, continuation(), None)?;
        assert_eq!(full["lines"], value["lines"]);
        assert_eq!(full["next_offset"], 101);
        assert_eq!(full["next_call"]["arguments"]["offset"], 101);
        assert_eq!(full["next_call"]["arguments"]["max_reply_bytes"], 16384);
        for page in [&small, &full] {
            let arguments = &page["next_call"]["arguments"];
            for name in [
                "instruction_limit",
                "instruction_address",
                "instruction_before",
                "immediates",
            ] {
                assert!(arguments.get(name).is_none(), "unneeded {name}");
            }
            assert_eq!(arguments["with_evidence"], true);
        }
        Ok(())
    }

    #[test]
    fn oversized_single_line_and_multiline_mismatch_retry_same_offset() -> Result<()> {
        let one = json!({"lines": [{"text": "b".repeat(3000)}], "next_offset": null});
        let original_size = json_bytes(&one)?;
        let retry = fit_decompile_reply(one, 12, 1024, continuation(), None)?;
        assert_eq!(retry["offset"], 12);
        assert_eq!(retry["required_bytes"], original_size);
        assert_eq!(retry["retry"]["arguments"]["offset"], 12);
        assert!(retry.get("next_offset").is_none());

        let mismatch = json!({
            "pseudocode": format!("{}\nextra\n", "a".repeat(2000)),
            "next_offset": 13,
            "decompilation": {"line_count": 14},
        });
        let size = json_bytes(&mismatch)?;
        let retry = fit_decompile_reply(mismatch.clone(), 12, 1024, continuation(), None)?;
        assert_eq!(retry["error"], "reply_budget_too_small");
        assert_eq!(retry["retry_offset"], 12);
        assert!(retry.get("next_offset").is_none());
        // The retry has the bytes for the text as it is, with its cursor.
        let arguments = &retry["retry"]["arguments"];
        assert_eq!(arguments["offset"], 12);
        assert!(arguments.get("compact_evidence").is_none());
        let bytes = ordinal(&arguments["max_reply_bytes"]).context("bytes of the retry")?;
        assert!(bytes > size);
        assert_eq!(retry["required_bytes"], bytes);
        let page = fit_decompile_reply(mismatch.clone(), 12, bytes, continuation(), None)?;
        assert_eq!(page["pseudocode"], mismatch["pseudocode"]);
        assert_eq!(page["next_offset"], 13);
        assert_eq!(json_bytes(&page)?, bytes);
        Ok(())
    }

    #[test]
    fn prepares_and_small_terminal_replies_keep_the_original_shape() -> Result<()> {
        for value in [
            json!({"status": "preparing", "retry": continuation()}),
            json!({"status": "complete", "pseudocode": "ret;\n", "next_offset": null}),
            json!({"status": "not_found", "targets": []}),
        ] {
            assert_eq!(
                fit_decompile_reply(value.clone(), 0, 1024, continuation(), None)?,
                value
            );
        }
        Ok(())
    }

    #[test]
    fn retry_minimum_counts_the_digits_of_the_larger_budget() -> Result<()> {
        let value = json!({
            "lines": [{"text": "a".repeat(12000)}, {"text": "b".repeat(12000)}],
            "next_offset": null,
        });
        let retry = fit_decompile_reply(value.clone(), 0, 1024, continuation(), None)?;
        let minimum = ordinal(&retry["required_bytes"]).context("required retry bytes")?;
        let page = fit_decompile_reply(value, 0, minimum, continuation(), None)?;
        assert_eq!(json_bytes(&page)?, minimum);
        assert_eq!(page["next_offset"], 1);
        assert_eq!(page["next_call"]["arguments"]["max_reply_bytes"], minimum);
        Ok(())
    }

    #[test]
    fn exact_prefix_counts_cursor_and_line_count_width_changes() -> Result<()> {
        let rows: Vec<_> = (0..10)
            .map(|index| json!({"text": format!("{index}{}", "é".repeat(75))}))
            .collect();
        let mut value =
            json!({"lines": rows, "lines_returned": 11, "offset": 90, "next_offset": null});
        let mut expected = value.clone();
        expected["next_call"] = continuation();
        set_clipped(&mut expected, 90, 10, 2000)?;
        let budget = json_bytes(&expected)?;
        set_clipped(&mut expected, 90, 10, budget)?;
        assert_eq!(json_bytes(&expected)?, budget);
        value["lines"]
            .as_array_mut()
            .unwrap()
            .push(json!({"text": "tail".repeat(2000)}));
        let reply = fit_decompile_reply(value.clone(), 90, budget, continuation(), None)?;
        assert_eq!(reply, expected);
        assert_eq!(reply["next_offset"], 100);
        let tighter = fit_decompile_reply(value, 90, budget - 1, continuation(), None)?;
        assert_eq!(tighter["lines_returned"], 9);
        assert_eq!(tighter["next_offset"], 99);
        Ok(())
    }

    /// Lines the reader of a function's text gets with it go with the next
    /// line of the function and count in no offset.
    #[test]
    fn lines_that_are_not_the_function_s_count_in_no_offset() -> Result<()> {
        let code: Vec<String> = (0..60)
            .map(|index| format!("    v{index} = {index};\n"))
            .collect();
        let value = json!({
            "status": "complete",
            "offset": 95,
            "complete_text": true,
            "lines_returned": 60,
            "next_offset": null,
            "pseudocode": code.concat(),
            "decompilation": {"line_count": 155},
        });
        let note = format!("// {}\n", "n".repeat(300));
        let mut noted = value.clone();
        noted["pseudocode"] = json!(format!(
            "{note}{note}{}    int a;\n{}",
            code[0],
            code[1..].concat()
        ));
        let mut shown = ShownLines::each(60);
        shown.insert(0, 2);
        shown.insert(3, 1);
        let added = 2 * (note.len() + 1) + "    int a;\n".len() + 1;
        for budget in [900, 950, 951, 952, 953, 1000] {
            let plain = fit_decompile_reply(
                value.clone(),
                95,
                budget,
                continuation(),
                Some(&ShownLines::each(60)),
            )?;
            assert_eq!(
                plain,
                fit_decompile_reply(value.clone(), 95, budget, continuation(), None)?
            );
            let page = fit_decompile_reply(
                noted.clone(),
                95,
                budget + added,
                continuation(),
                Some(&shown),
            )?;
            assert_eq!(page["next_offset"], plain["next_offset"]);
            assert_eq!(page["lines_returned"], plain["lines_returned"]);
            let kept = plain["lines_returned"].as_u64().unwrap() as usize;
            assert!((2..60).contains(&kept), "{plain}");
            assert_eq!(
                page["pseudocode"],
                format!(
                    "{note}{note}{}    int a;\n{}",
                    code[0],
                    code[1..kept].concat()
                )
            );
            assert!(json_bytes(&page)? <= budget + added);
        }

        // No page is cut before the first line of the function and what
        // goes with it.
        let retry = fit_decompile_reply(noted.clone(), 95, 900, continuation(), Some(&shown))?;
        assert!(retry.get("pseudocode").is_none());
        let required = ordinal(&retry["required_bytes"]).context("required retry bytes")?;
        let page = fit_decompile_reply(noted.clone(), 95, required, continuation(), Some(&shown))?;
        assert_eq!(json_bytes(&page)?, required);
        assert_eq!(page["next_offset"], 96);
        // Without what says which lines they are nothing is cut.
        let retry = fit_decompile_reply(noted, 95, 1500, continuation(), None)?;
        assert!(retry.get("next_offset").is_none());
        Ok(())
    }
}
