//! `x ^ 0xffffffff` as `~x` in the readable view, where C computes the same
//! number for both.
//!
//! `x` is an expression of 32 bits, or of 64 beside 64 ones, whose type the
//! text itself says: by the declarations of the function, conversions and the
//! reads through them. Of an unsigned `x` both forms have one type. `~x` of an
//! `int32_t` is signed and the long form is not, so there the reader has to
//! make the same number of both: an unsigned operand of that size beside it,
//! or a place or conversion of no more bits.

use super::*;

struct Unknown;

impl Places for Unknown {
    fn place(&self, _: &str) -> Option<Type> {
        None
    }

    fn argument(&self, _: &str, _: usize, _: usize, _: usize, _: usize) -> Option<Type> {
        None
    }
}

/// Writes the complements of the function `lines`, whose header is the line
/// `header`, with `~`.
pub(crate) fn complements(lines: &mut [String], header: usize) {
    if !(lines[header..].iter()).any(|line| line.contains(" ^ 0xffffffff")) {
        return;
    }
    let names = names(&lines[header..]);
    for line in &mut lines[header + 1..] {
        // Each step leaves one ` ^ ` less.
        while line.contains(" ^ 0xffffffff")
            && let Some(shorter) = one(line, &names)
        {
            *line = shorter;
        }
    }
}

/// The types the header and the declarations in `lines` give the names.
fn names(lines: &[String]) -> Names {
    let mut names = Names::default();
    let mut declare = |name: &str, ty: Type| {
        names
            .types
            .entry(name.to_owned())
            .and_modify(|known| *known = known.filter(|known| *known == ty))
            .or_insert(Some(ty));
    };
    for (name, ty) in parameters(&lines[0]) {
        declare(&name, ty);
    }
    for code in lines[1..].iter().filter_map(|line| operand::code(line)) {
        let at = code.len() - code.trim_start().len();
        let head = match code[at..].strip_prefix("for (") {
            Some(first) => first.split_inclusive(';').next().unwrap_or_default(),
            None => &code[at..],
        };
        let head = head.strip_prefix("extern ").unwrap_or(head);
        let one = || declaration(head, 0).map(|(end, ty, names)| vec![(0, end, ty, names)]);
        for (_, _, ty, declared) in declarations(head, 0).or_else(one).unwrap_or_default() {
            for name in &declared {
                declare(name, ty);
            }
        }
    }
    names
}

/// The parameters of the function `header` declares.
fn parameters(header: &str) -> Vec<(String, Type)> {
    let Some(code) = operand::code(header) else {
        return Vec::new();
    };
    let Some(close) = code.rfind(')') else {
        return Vec::new();
    };
    let Ok(Some((open, _))) = operand::enclosing(&code, close, close) else {
        return Vec::new();
    };
    code[open + 1..close]
        .split(',')
        .filter_map(|parameter| {
            let parameter = parameter.trim();
            let before =
                parameter.trim_end_matches(|c: char| c.is_ascii_alphanumeric() || c == '_');
            let name = &parameter[before.len()..];
            (is_name(name) && before.ends_with([' ', '*', '&']))
                .then(|| (name.to_owned(), spelled(before)))
        })
        .collect()
}

/// `text` with one of its complements written with `~`.
fn one(text: &str, names: &Names) -> Option<String> {
    let line = line(text, names, &Unknown)?;
    let nodes = &line.nodes;
    let (index, value) = nodes.iter().enumerate().find_map(|(index, node)| {
        let Kind::Binary("^", value, ones) = node.kind else {
            return None;
        };
        let ty = nodes[value].ty.int()?;
        let all = match (ty.bits, &nodes[ones].kind) {
            (32, Kind::Number(0xffff_ffff)) => true,
            (64, Kind::Number(number)) => *number == u64::MAX,
            _ => false,
        };
        let exact = all && (!ty.signed || takes_low_bits(&line, index, ty.bits));
        // A comment beside the operator would be lost.
        let plain = !text[nodes[value].to..node.to].contains("/*");
        (exact && plain).then_some((index, value))
    })?;
    let (from, to) = (nodes[index].from, nodes[index].to);
    let operand = &text[nodes[value].from..nodes[value].to];
    let shown = match nodes[value].kind {
        Kind::Binary(..) | Kind::Choice(..) | Kind::Assign(..) => format!("~({operand})"),
        _ => format!("~{operand}"),
    };
    // `~x` needs no parentheses beside any operator.
    let around = nodes.iter().find(|node| {
        matches!(node.kind, Kind::Group(inner) if inner == index)
            && text[node.from..node.to].len() == to - from + 2
    });
    let (from, to) = around.map_or((from, to), |group| (group.from, group.to));
    Some(format!("{}{shown}{}", &text[..from], &text[to..]))
}

/// Whether what reads the node `index`, an integer of `bits`, makes the same
/// number of a signed and an unsigned one.
fn takes_low_bits(line: &Line, index: usize, bits: u32) -> bool {
    let nodes = &line.nodes;
    let fits = |ty: Type| ty.int().is_some_and(|ty| ty.bits <= bits);
    let unsigned = |node: usize| {
        nodes[node].ty
            == Type::Int(Int {
                bits,
                signed: false,
            })
    };
    if let Some((_, role)) = line.roots.iter().find(|(root, _)| *root == index) {
        return match role {
            Role::Given(_, _, ty) => fits(*ty),
            Role::Truth => true,
            _ => false,
        };
    }
    nodes.iter().enumerate().any(|(at, node)| match node.kind {
        Kind::Group(inner) if inner == index => takes_low_bits(line, at, bits),
        Kind::Cast(ty, value) if value == index => fits(ty),
        Kind::Assign(place, value) if value == index => fits(nodes[place].ty),
        Kind::Binary(
            "&" | "|" | "^" | "+" | "-" | "*" | "/" | "%" | "<" | ">" | "<=" | ">=" | "==" | "!=",
            one,
            two,
        ) => one == index && unsigned(two) || two == index && unsigned(one),
        _ => false,
    })
}

#[cfg(test)]
mod tests {
    use super::complements;

    /// The lines of `body` in a function with a parameter of each kind.
    fn written(body: &str) -> String {
        let header = "void f(uint32_t *rcx, int elem, uint64_t r8, const char *name) {";
        let mut lines: Vec<String> = std::iter::once(header)
            .chain(body.lines())
            .chain(["}"])
            .map(str::to_owned)
            .collect();
        complements(&mut lines, 0);
        lines[1..lines.len() - 1].join("\n")
    }

    const LOCALS: &str = "    uint32_t v1, v2;
    int32_t v3, v4;
    uint64_t v5;
    uint32_t *v6;
    uint16_t v7;
    int64_t v8;
";

    fn check(from: &str, to: &str) {
        let written = written(&format!("{LOCALS}    {from}"));
        assert_eq!(written.strip_prefix(LOCALS), Some(&*format!("    {to}")));
    }

    #[test]
    fn the_readable_view_writes_them_before_the_short_assignments() {
        let text = "uint32_t f(uint32_t *rcx, uint32_t rdx) {
    uint32_t v1 = *rcx;
    *rcx = *rcx & (((uint32_t)1 << (rdx & 0x1f)) ^ 0xffffffff);
    return v1;
}";
        let mut lines: Vec<String> = text.lines().map(str::to_owned).collect();
        crate::decompile::guesses::apply(&mut lines, true, &Default::default());
        assert_eq!(lines[2], "    *rcx &= ~((uint32_t)1 << (rdx & 0x1f));");
    }

    #[test]
    fn an_unsigned_expression_of_the_masks_size_is_complemented() {
        for (from, to) in [
            (
                "*v6 = *v6 & (((uint32_t)1 << (v1 & 0x1f)) ^ 0xffffffff);",
                "*v6 = *v6 & ~((uint32_t)1 << (v1 & 0x1f));",
            ),
            (
                "v2 = ((v1 << 0xf) ^ 0xffffffff) + v1;",
                "v2 = ~(v1 << 0xf) + v1;",
            ),
            ("v2 = v1 ^ v2 ^ 0xffffffff;", "v2 = ~(v1 ^ v2);"),
            (
                "if (((v2 = v6[1]) ^ 0xffffffff) & v1) return;",
                "if (~(v2 = v6[1]) & v1) return;",
            ),
            (
                "v1 = *(uint32_t*)(v5 + 0x24) ^ 0xffffffff;",
                "v1 = ~*(uint32_t*)(v5 + 0x24);",
            ),
            ("*rcx = *rcx ^ 0xffffffff;", "*rcx = ~*rcx;"),
            ("g((rcx[3] ^ 0xffffffff) & 1);", "g(~rcx[3] & 1);"),
            (
                "v5 = (v5 + 7) & ((r8 - 1) ^ 0xffffffffffffffff);",
                "v5 = (v5 + 7) & ~(r8 - 1);",
            ),
            (
                "v5 = (uint64_t)name ^ 0xffffffffffffffff;",
                "v5 = ~(uint64_t)name;",
            ),
            (
                "v5 = (v5 ^ 0xffffffffffffffff ^ v8) & 1;",
                "v5 = (~v5 ^ v8) & 1;",
            ),
            (
                "for (uint32_t i = (v1 + 1) ^ 0xffffffff; i != 0; i++) {",
                "for (uint32_t i = ~(v1 + 1); i != 0; i++) {",
            ),
            (
                "v2 = (v1 ^ 0xffffffff) + (v2 ^ 0xffffffff);",
                "v2 = ~v1 + ~v2;",
            ),
        ] {
            check(from, to);
        }
    }

    #[test]
    fn a_signed_number_is_where_the_reader_makes_it_unsigned_or_cuts_it() {
        for (from, to) in [
            ("v1 = v2 & (v3 ^ 0xffffffff);", "v1 = v2 & ~v3;"),
            ("v3 = v4 ^ 0xffffffff;", "v3 = ~v4;"),
            ("v1 = elem ^ 0xffffffff;", "v1 = ~elem;"),
            ("v5 = (uint32_t)(v3 ^ 0xffffffff);", "v5 = (uint32_t)~v3;"),
            (
                "if (v1 < (v3 ^ 0xffffffff)) return;",
                "if (v1 < ~v3) return;",
            ),
        ] {
            check(from, to);
        }
        for kept in [
            // 64 bits take the sign.
            "v5 = v3 ^ 0xffffffff;",
            "v5 = v5 & (v3 ^ 0xffffffff);",
            "v5 = (uint64_t)(v3 ^ 0xffffffff);",
            "g(v3 ^ 0xffffffff);",
            "return v3 ^ 0xffffffff;",
            // Signed, the sum could overflow, and the rest decides otherwise.
            "v3 = (elem ^ 0xffffffff) + v4;",
            "if ((v3 ^ 0xffffffff) < v4) return;",
            "v1 = (v3 ^ 0xffffffff) >> 3;",
            "v1 = v1 >> (v3 ^ 0xffffffff);",
            "v1 = v2 ? v3 ^ 0xffffffff : v4;",
        ] {
            check(kept, kept);
        }
    }

    #[test]
    fn another_size_or_an_unknown_type_is_left() {
        for kept in [
            "v5 = r8 ^ 0xffffffff;",
            "v5 = v5 & ((r8 - 1) ^ 0xffffffff);",
            "v1 = v7 ^ 0xffffffff;",
            "v1 = (uint8_t)v1 ^ 0xffffffff;",
            "v5 = (v1 + 1) ^ 0xffffffffffffffff;",
            "v1 = rbx ^ 0xffffffff;",
            "v1 = s->count ^ 0xffffffff;",
            "v1 = g(v1) ^ 0xffffffff;",
            "v1 = (v1 + 1) ^ 0xfffffffe;",
            "v1 = (v1 + 1) /* note */ ^ 0xffffffff;",
            "g(\"(v1 + 1) ^ 0xffffffff\");",
            // `^` takes less than `==` and `&` take.
            "return v1 == v2 ^ 0xffffffff;",
            "v1 = v1 + 1 ^ 0xffffffff & v2;",
        ] {
            check(kept, kept);
        }
        let two = "    uint32_t v1 = g(1);
    v1 = (v1 + 1) ^ 0xffffffff;
    uint64_t v1 = g(2);";
        assert_eq!(written(two), two);
    }
}
