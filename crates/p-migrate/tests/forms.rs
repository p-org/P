#![forbid(unsafe_code)]
//! What each old form becomes. `p-test-harness` checks on all models that they still do the same.

use std::collections::BTreeSet;

use p_migrate::{Options, migrate};
use p_span::SourceMap;

/// The new text and the notes. Both texts have to be correct, and the new one is final.
fn migrated_with(source: &str, options: &Options) -> (String, Vec<String>) {
    let once = |source: &str| {
        let mut sm = SourceMap::new();
        let file = sm.add_file("M.p", source.to_string());
        let parsed = p_syntax::parse(file, source);
        assert!(parsed.errors.is_empty(), "{:#?}\n{source}", parsed.errors);
        let files = [parsed.file];
        let (program, errors) = p_sema::analyze(&sm, &files, true);
        assert!(!errors.has_errors(), "{:#?}\n{source}", errors.diagnostics);
        let new = migrate(&sm, &files, &program, options);
        let place = |span: p_span::Span| &source[span.start as usize..span.end as usize];
        let notes = new.notes.iter().map(|n| {
            let span = n.labels[0].span;
            format!("{}: {}", place(span), n.message)
        });
        let notes: Vec<String> = notes.collect();
        let text = new.texts.into_iter().next();
        (text.map_or(source.to_string(), |(_, text)| text), notes)
    };
    let (text, notes) = once(source);
    let (again, _) = once(&text);
    assert_eq!(again, text);
    (text, notes)
}

fn migrated(source: &str) -> (String, Vec<String>) {
    let options = Options {
        keep_queues: false,
        ..Options::default()
    };
    migrated_with(source, &options)
}

/// Checks declarations that need nobody to look at them.
#[track_caller]
fn check(old: &str, new: &str) {
    let (text, notes) = migrated(old);
    assert_eq!(text, new);
    assert!(notes.is_empty(), "{notes:?}");
}

/// Checks statements in a machine with some variables.
#[track_caller]
fn check_code(old: &str, new: &str) {
    let program = |code: &str| {
        format!(
            "type tPair = (a: int, b: seq[int]);
type tOne = (one: int);
enum Color {{ RED, GREEN }}
event e: (int, int);
event empty;
machine Main {{
    var s: seq[int]; var ss: seq[seq[int]]; var u: set[int]; var m: map[int, int];
    var ms: map[int, seq[int]]; var p: tPair; var n: int; var x: float; var t: string; var b: bool;
    start state S {{
        entry {{
{code}
        }}
        ignore e, empty;
    }}
    state Next {{ entry (both: (int, int)) {{ }} ignore e, empty; }}
    fun touch(): int {{ s = []; return 1; }}
}}
machine Other {{ start state S {{ entry (both: (int, int)) {{ }} }} }}
machine Fields(first: int, second: int) {{ start state S {{ }} }}
fun two(): seq[int] {{ return [1, 2]; }}
"
        )
    };
    let (text, notes) = migrated(&program(old));
    assert_eq!(text, program(new));
    assert!(notes.is_empty(), "{notes:?}");
}

/// The notes for statements in a machine, which stay as they are.
#[track_caller]
fn check_notes(source: &str, expected: &[&str]) {
    let (text, notes) = migrated(source);
    assert_eq!(text, source);
    assert_eq!(notes, expected);
}

#[test]
fn sequences_have_methods() {
    check_code("s += (0, n);", "s.insert(0, n);");
    check_code("s += (n + 1, (n));", "s.insert(n + 1, n);");
    check_code(
        "s += ((n + 1) * 2, (n + 1) * 2);",
        "s.insert((n + 1) * 2, (n + 1) * 2);",
    );
    check_code("s -= (0);", "s.removeAt(0);");
    check_code("s -= n - 1;", "s.removeAt(n - 1);");
    check_code(
        "ss[0] -= (sizeof(ss[0]) - 1);",
        "ss[0].removeAt(ss[0].size() - 1);",
    );
}

#[test]
fn an_insert_at_the_end_appends() {
    check_code("s += (sizeof(s), n);", "s.append(n);");
    check_code("s += (sizeof( s ), (n + 1) * 2);", "s.append((n + 1) * 2);");
    check_code("p.b += (sizeof(p.b), 1);", "p.b.append(1);");
    check_code("ms[n] += (sizeof(ms[n]), 1);", "ms[n].append(1);");
    check_code("ms[p.a] += (sizeof(ms[p.a]), 1);", "ms[p.a].append(1);");
    check_code("ss[0] += (sizeof(ss[0]), 1);", "ss[0].append(1);");
    // Another place, or not surely the same one.
    check_code("s += (sizeof(p.b), 1);", "s.insert(p.b.size(), 1);");
    check_code(
        "ss[0] += (sizeof(ss[1]), 1);",
        "ss[0].insert(ss[1].size(), 1);",
    );
    check_code(
        "ms[n + 1] += (sizeof(ms[n + 1]), 1);",
        "ms[n + 1].insert(ms[n + 1].size(), 1);",
    );
    check_code("s += (sizeof(s) - 1, 1);", "s.insert(s.size() - 1, 1);");
}

#[test]
fn an_insert_whose_value_changes_the_sequence_does_not_append() {
    check_code("s += (sizeof(s), touch());", "s.insert(s.size(), touch());");
    check_code(
        "s += (sizeof(s), 1 + touch());",
        "s.insert(s.size(), 1 + touch());",
    );
    // Nothing else can change a variable of the function.
    let code = |last: &str| format!("var l: seq[int];\n{last}");
    check_code(
        &code("l += (sizeof(l), touch());"),
        &code("l.append(touch());"),
    );
}

#[test]
fn sets_and_maps_have_methods() {
    check_code("u += (n);", "u.add(n);");
    check_code("u += ((n + 1) * 2);", "u.add((n + 1) * 2);");
    check_code("u -= (n);", "u.remove(n);");
    check_code("u -= n;", "u.remove(n);");
    check_code("m += (1, 2);", "m.insertNew(1, 2);");
    check_code("m -= (1);", "m.remove(1);");
    check_code("ms[1] += (0, 5);", "ms[1].insert(0, 5);");
}

#[test]
fn arithmetic_stays() {
    for same in [
        "n += (1);",
        "n += 1;",
        "n -= 1;",
        "n -= (n + 1);",
        "t += \"a\";",
        "x -= 1.5;",
    ] {
        check_code(same, same);
    }
}

#[test]
fn sizes_and_values_are_methods() {
    check_code(
        "n = sizeof(s) + sizeof(u) * sizeof(m);",
        "n = s.size() + u.size() * m.size();",
    );
    check_code("n = sizeof((s));", "n = s.size();");
    check_code("n = sizeof(two());", "n = two().size();");
    check_code("n = sizeof(ms[1]) - 1;", "n = ms[1].size() - 1;");
    check_code("n = sizeof([1, 2]);", "n = [1, 2].size();");
    check_code(
        "n = sizeof(if (b) s else p.b);",
        "n = (if (b) s else p.b).size();",
    );
    check_code("n = sizeof(s as seq[int]);", "n = (s as seq[int]).size();");
    check_code("s = values(m);", "s = m.values();");
    check_code(
        "n = values(m)[sizeof(values(m)) - 1];",
        "n = m.values()[m.values().size() - 1];",
    );
    check_code("n = sizeof(values(ms)[0]);", "n = ms.values()[0].size();");
}

#[test]
fn keys_of_a_map() {
    check_code("b = n in keys(m);", "b = n in m;");
    check_code(
        "b = !(n in keys(ms)) && n in keys((m));",
        "b = !(n in ms) && n in m;",
    );
    check_code("n = sizeof(keys(m));", "n = m.size();");
    check_code("n = keys(m)[0];", "n = m.keys()[0];");
    check_code("n = choose(keys(m));", "n = choose(m.keys());");
    check_code("print format(\"{0}\", keys(m));", "print f\"{m.keys()}\";");
    check_code(
        "var k: int;\nforeach (k in keys(m)) { n = n + k; }",
        "for (k in m.keys()) { n = n + k; }",
    );
}

#[test]
fn keys_as_a_sequence_need_a_person() {
    let source = "machine Main { var s: seq[int]; var m: map[int, int];
    start state S { entry { s = keys(m); assert keys(m) == s; } } }";
    let note = "keys(m): `keys(m)` is a sequence, and `m.keys()` is a set";
    check_notes(source, &[note, note]);
}

#[test]
fn format_becomes_an_f_string() {
    let cases = [
        (r#"format("a")"#, r#""a""#),
        (r#"format("a {0} b", n)"#, r#"f"a {n} b""#),
        (r#"format ("{0}{1}", n, s)"#, r#"f"{n}{s}""#),
        (r#"format("{0} {0}", n)"#, r#"f"{n} {n}""#),
        (
            r#"format("{1} {0}", n, m[1])"#,
            r#"format("{1} {0}", n, m[1])"#,
        ),
        (r#"format("{1} {0}", n, sizeof(s))"#, r#"f"{s.size()} {n}""#),
        (r#"format("{{0}} {0}", n)"#, r#"f"{{0}} {n}""#),
        (r#"format("{{0}}")"#, r#"f"{{0}}""#),
        (r#"format("{0}", {1, 2})"#, r#"f"{ {1, 2} }""#),
        (r#"format("{0}", {1: 2}[1])"#, r#"f"{ {1: 2}[1]}""#),
        (r#"format("{0}", [{1}])"#, r#"f"{[{1}]}""#),
        (r#"format("{0}", (a = 1, b = 2))"#, r#"f"{(a = 1, b = 2)}""#),
        (r#"format("{0}", (n + 1) * 2)"#, r#"f"{(n + 1) * 2}""#),
        (r#"format("{0}", "a \"b\"")"#, r#"f"{"a \"b\""}""#),
        (
            r#"format("{0} \"\\", format("{0}", n))"#,
            r#"f"{f"{n}"} \"\\""#,
        ),
        (r#"format("{0}", touch())"#, r#"f"{touch()}""#),
        ("format(\"a\n{0}\", n)", r#"f"a\n{n}""#),
        ("format(\"{0}\",\n    n\n  + 1)", r#"f"{n + 1}""#),
    ];
    for (old, new) in cases {
        if old == new {
            continue;
        }
        check_code(&format!("print {old};"), &format!("print {new};"));
    }
}

#[test]
fn format_keeps_the_order_in_which_its_values_run() {
    let source = "machine Main { fun next(): int { return 1; }
    start state S { entry { print format(\"{1} {0}\", next(), 2); print format(\"{0} {0}\", $); print format(\"{0} {0}\", (1, next())); print format(\"{0} {0}\", (a = next(),)); } } }";
    let text = "`format` uses its values in another order, and one of them does something";
    check_notes(
        source,
        &[
            &format!("format(\"{{1}} {{0}}\", next(), 2): {text}"),
            &format!("format(\"{{0}} {{0}}\", $): {text}"),
            &format!("format(\"{{0}} {{0}}\", (1, next())): {text}"),
            &format!("format(\"{{0}} {{0}}\", (a = next(),)): {text}"),
        ],
    );
}

#[test]
fn comments_stay() {
    check_code(
        "print format(\"{0} {1}\", // first\n n, /* second */ s);",
        "print f\"{n} {s}\" // first\n/* second */;",
    );
    check_code("s += (0, /* zero */ n);", "s.insert(0, /* zero */ n);");
    check_code(
        "s += (/* end */ sizeof(s), n); // done",
        "s.append( /* end */ n); // done",
    );
    check_code("n = sizeof(/* it */ s);", "n = /* it */ s.size();");
}

#[test]
fn a_payload_is_one_value() {
    check_code("send this, e, 1, 2;", "send this, e, (1, 2);");
    check_code(
        "send (this), (e), (1), (n + 1) * 2;",
        "send (this), (e), ((1), (n + 1) * 2);",
    );
    check_code("raise e, 1, n + 2;", "raise e, (1, n + 2);");
    check_code("announce e, n, n;", "announce e, (n, n);");
    check_code("goto Next, 1, (2);", "goto Next, (1, (2));");
    check_code("new Other(1, 2);", "new Other((1, 2));");
    check_code(
        "var o: machine;\no = new Other((1), (2));",
        "var o: machine;\no = new Other(((1), (2)));",
    );
    for same in [
        "send this, e, (1, 2);",
        "goto Next, (1, 2);",
        "new Other((1, 2));",
        "new Fields(1, 2);",
        "new Fields(first = 1, second = 2);",
        "raise empty;",
    ] {
        check_code(same, same);
    }
}

#[test]
fn an_empty_event_has_no_payload() {
    check_code("send this, empty, null;", "send this, empty;");
    check_code("send this, (empty), null;", "send this, (empty);");
    check_code("raise empty, null;", "raise empty;");
    check_code("announce empty, null;", "announce empty;");
}

#[test]
fn one_unnamed_field_is_just_the_value() {
    check(
        "type tId = (int);
event got: (tId);
machine Main {
    var one: (int); var next: seq[(int)]; var n: int; var b: bool;
    start state S {
        entry {
            one = (3,); one = (n + 1,); one = ((n),); next = [(4,)];
            n = one.0; n = (one).0 + next[0].0; one.0 = 5; next[0].0 = 6;
            send this, got, ((n,),);
        }
        on got do (id: (tId)) { n = (id.0).0; }
    }
    fun same(id: (int)): (int) { return (id.0,); }
}
",
        "type tId = int;
event got: tId;
machine Main {
    var one: int; var next: seq[int]; var n: int; var b: bool;
    start state S {
        entry {
            one = 3; one = (n + 1); one = n; next = [4];
            n = one; n = (one) + next[0]; one = 5; next[0] = 6;
            send this, got, n;
        }
        on got do (id: tId) { n = (id); }
    }
    fun same(id: int): int { return id; }
}
",
    );
    // With a name, it is a record.
    let same = "type tOne = (one: int);\nmachine Main { var t: tOne; var n: int; start state S { \
                entry { t = (one = 1,); n = t.one; } } }\n";
    check(same, same);
}

#[test]
fn casts_and_implications_get_parentheses() {
    check_code("n = n + 1 to int;", "n = (n + 1) to int;");
    check_code("n = (n + 1) * 2 to int;", "n = ((n + 1) * 2) to int;");
    check_code("x = (n + 1) to float;", "x = (n + 1) to float;");
    check_code("x = n to float;", "x = n to float;");
    check_code("x = 1.0 + (n to float);", "x = 1.0 + (n to float);");
    check(
        "machine Main { var a: bool; start state S { } }
invariant left: forall (m: Main) :: m.a ==> m.a ==> m.a;
invariant more: forall (m: Main) :: (m.a) ==> !m.a ==> m.a ==> (m.a);
invariant clear: forall (m: Main) :: (m.a ==> m.a) ==> (m.a ==> m.a);
",
        "machine Main { var a: bool; start state S { } }
invariant left: forall (m: Main) :: (m.a ==> m.a) ==> m.a;
invariant more: forall (m: Main) :: (((m.a) ==> !m.a) ==> m.a) ==> (m.a);
invariant clear: forall (m: Main) :: (m.a ==> m.a) ==> (m.a ==> m.a);
",
    );
}

#[test]
fn a_loop_declares_its_variable() {
    check_code(
        "var i: int;\nforeach (i in s) { n = n + i; }",
        "for (i in s) { n = n + i; }",
    );
    check_code(
        "            var i, j: int;\n            foreach (i in s) print \"a\";\n            j = 2;",
        "            var j: int;\n            for (i in s) print \"a\";\n            j = 2;",
    );
    // Several loops, also one in another, each with its variable.
    check_code(
        "var i: int; // each\nvar j: int;\nforeach (i in s) { foreach (j in u) { n = i + j; } }\nforeach (i in m) { }",
        "// each\nfor (i in s) { for (j in u) { n = i + j; } }\nfor (i in m) { }",
    );
}

#[test]
fn a_loop_variable_that_is_used_elsewhere_gets_another_name() {
    // The loop does not need the old value, and nobody reads the last one.
    check_code(
        "var i: int;\ni = 0;\nwhile (i < 3) { i = i + 1; }\nforeach (i in s) { n = i; }",
        "var i: int;\ni = 0;\nwhile (i < 3) { i = i + 1; }\nfor (i_2 in s) { n = i_2; }",
    );
    check_code(
        "var i: int;\nforeach (i in s) { n = i; }\ni = 1;\nn = i;",
        "var i: int;\nfor (i_2 in s) { n = i_2; }\ni = 1;\nn = i;",
    );
    // A name that is taken.
    check_code(
        "var i, i_2: int;\nforeach (i in s) { n = i; }\ni = 1; i_2 = i;",
        "var i, i_2: int;\nfor (i_3 in s) { n = i_3; }\ni = 1; i_2 = i;",
    );
}

#[test]
fn a_loop_variable_that_is_read_later_is_copied() {
    check_code(
        "var i: int;\nforeach (i in s) { n = i; }\nn = i;",
        "var i: int;\nfor (i_2 in s) { i = i_2; n = i; }\nn = i;",
    );
    check_code(
        "var i: int;\nforeach (i in s) { }\nn = i;",
        "var i: int;\nfor (i_2 in s) { i = i_2;  }\nn = i;",
    );
    check_code(
        "var i: int;\nforeach (i in s) n = i;\nn = i;",
        "var i: int;\nfor (i_2 in s) { i = i_2; n = i; }\nn = i;",
    );
    check_code(
        "var i: int;\nforeach (i in s) {\n    // use it\n    n = i;\n}\nn = i;",
        "var i: int;\nfor (i_2 in s) {\n    // use it\n    i = i_2;\n    n = i;\n}\nn = i;",
    );
    // Only sometimes there is a new value.
    check_code(
        "var i: int;\nforeach (i in s) { }\nif (b) { i = 1; }\nn = i;",
        "var i: int;\nfor (i_2 in s) { i = i_2;  }\nif (b) { i = 1; }\nn = i;",
    );
    // The next round reads it.
    check_code(
        "var i: int;\nwhile (n < 3) { n = n + i; foreach (i in s) { } }",
        "var i: int;\nwhile (n < 3) { n = n + i; for (i_2 in s) { i = i_2;  } }",
    );
    // `break` skips the new value.
    check_code(
        "var i: int;\nwhile (n < 3) { foreach (i in s) { } if (b) { break; } i = 1; }\nn = i;",
        "var i: int;\nwhile (n < 3) { for (i_2 in s) { i = i_2;  } if (b) { break; } i = 1; }\nn = i;",
    );
}

#[test]
fn a_loop_that_changes_its_variable_copies_it() {
    check_code(
        "var i: int;\nforeach (i in s) { i = i + 1; n = i; }",
        "var i: int;\nfor (i_2 in s) { i = i_2; i = i + 1; n = i; }",
    );
    check_code(
        "var i: seq[int];\nforeach (i in ss) { i += (0, 1); n = sizeof(i); }",
        "var i: seq[int];\nfor (i_2 in ss) { i = i_2; i.insert(0, 1); n = i.size(); }",
    );
    // The inner loop changes the variable of the outer one.
    check_code(
        "var i: int;\nforeach (i in s) { foreach (i in u) { } n = i; }",
        "var i: int;\nfor (i_2 in s) { i = i_2; for (i_3 in u) { i = i_3;  } n = i; }",
    );
}

#[test]
fn a_field_keeps_the_last_element() {
    check_code("foreach (n in s) { }", "for (n_2 in s) { n = n_2;  }");
}

#[test]
fn a_wider_variable_stays() {
    check_code(
        "var a: any;\nforeach (a in s) { print format(\"{0}\", a); }",
        "var a: any;\nfor (a_2 in s) { a = a_2; print f\"{a}\"; }",
    );
}

#[test]
fn a_loop_variable_cannot_hide_a_name() {
    // The variable at the start of a function can.
    check_code(
        "var s: int;\nforeach (s in u) { n = s; }",
        "for (s_2 in u) { n = s_2; }",
    );
    check_code(
        "var RED: int;\nforeach (RED in u) { n = RED; }",
        "for (RED_2 in u) { n = RED_2; }",
    );
}

#[test]
fn an_invariant_that_reads_the_loop_variable_needs_the_copy() {
    check_code(
        "var i: int;\nforeach (i in u) invariant i > 0; { }",
        "var i: int;\nfor (i_2 in u) invariant i > 0; { i = i_2;  }",
    );
}

#[test]
fn a_declaration_with_a_value_stays() {
    check_code(
        "n = 1;\nvar i = n;\nforeach (i in s) { }",
        "n = 1;\nvar i = n;\nfor (i_2 in s) { }",
    );
}

#[test]
fn loops_in_all_kinds_of_code() {
    check(
        "event a; event b;
machine Main {
    start state S {
        entry (x: int) { var i: int; foreach (i in [1]) { } }
        exit { var i: int; foreach (i in [1]) { } }
        on a goto T with { var i: int; foreach (i in [1]) { } }
        on b do { receive { case a: { var i: int; foreach (i in [1]) { } } } }
    }
    state T { ignore a, b; }
    fun f() { var i: int; foreach (i in [1]) { } }
}
fun g() { var i: int; foreach (i in [1]) { } }
",
        "event a; event b;
machine Main {
    start state S {
        entry (x: int) { for (i in [1]) { } }
        exit { for (i in [1]) { } }
        on a goto T with { for (i in [1]) { } }
        on b do { receive { case a { for (i in [1]) { } } } }
    }
    state T { ignore a, b; }
    fun f() { for (i in [1]) { } }
}
fun g() { for (i in [1]) { } }
",
    );
}

#[test]
fn cases_have_no_colon_and_idle_has_a_name() {
    check(
        "event a; event b;
machine Main {
    var n: int;
    start state S {
        on a do { receive { case a, b: { } case halt : { n = 1; } } }
        on null do { n = 2; }
        ignore b;
    }
    state T { on null goto S; defer a; on b do { receive { case null: { } case b: { } } } }
}
",
        "event a; event b;
machine Main {
    var n: int;
    start state S {
        on a do { receive { case a, b { } case halt { n = 1; } } }
        on idle do { n = 2; }
        ignore b;
    }
    state T { on idle goto S; defer a; on b do { receive { case idle { } case b { } } } }
}
",
    );
}

#[test]
fn other_uses_of_null_need_a_person() {
    let source = "event e: any;
machine Main { var m: machine;
    start state S { entry { m = null; if (m == null) { send this, e, null; } } ignore e; } }";
    let note = "null: P 4 has no `null`";
    check_notes(source, &[note, note, note]);
}

#[test]
fn proofs_have_small_letters_and_axioms_have_names() {
    check(
        "event e: int;
pure f(n: int): int;
machine Main { var n: int; start state S { on e do { } } state T { ignore e; } }
axiom forall (n: int) :: f(n) > 0;
axiom named: f(1) == 1;
paxiom other: f(2) == 2;
axiom (f(3) == 3);
init-condition forall (m: Main) :: m.n == 0;
init-holds true;
init forall (m: Main) :: m.n == 0;
Lemma small { invariant one: forall (m: Main) :: m.n == 0; }
Theorem big { invariant two: forall (m: Main) :: m.n == 0; }
lemma kept { invariant three: true; }
Proof { prove small; }
Proof last { prove big using small; }
proof again { prove kept; }
",
        "event e: int;
pure f(n: int): int;
machine Main { var n: int; start state S { on e do { } } state T { ignore e; } }
axiom axiom_0: forall (n: int) :: f(n) > 0;
axiom named: f(1) == 1;
axiom other: f(2) == 2;
axiom axiom_3: (f(3) == 3);
init forall (m: Main) :: m.n == 0;
init true;
init forall (m: Main) :: m.n == 0;
lemma small { invariant one: forall (m: Main) :: m.n == 0; }
theorem big { invariant two: forall (m: Main) :: m.n == 0; }
lemma kept { invariant three: true; }
proof { prove small; }
proof last { prove big using small; }
proof again { prove kept; }
",
    );
}

#[test]
fn the_order_of_messages_and_new_ones_have_words() {
    check(
        "event e: int;
machine Main { start state S { on e do { } } state T { ignore e; } }
invariant c: forall (x: e, y: e) :: x <~ y || y ≺ x || x == y;
Theorem t { invariant d: forall (m: Main) :: new_sends s => (s is e) && s == s; }
",
        "event e: int;
machine Main { start state S { on e do { } } state T { ignore e; } }
invariant c: forall (x: e, y: e) :: x before y || y before x || x == y;
theorem t { invariant d: forall (m: Main) :: forall new (s: event) :: (s is e) && s == s; }
",
    );
}

#[test]
fn the_number_of_a_state_needs_a_person() {
    let source = "machine Main { start state S { } }
invariant a: forall (m: Main) :: stateOf(m) == 0;";
    check_notes(source, &["stateOf(m): P 4 has no `stateOf`"]);
}

#[test]
fn each_machine_that_takes_messages_keeps_its_queue() {
    let program = |[a, b, c, d, f]: [&str; 5], halt: &str| {
        format!(
            "event e: machine;
machine Takes{a} {{ start state S {{ ignore e; }} }}
machine Waits (n: int){b}
{{
    start state S {{ entry {{ if (n > 1) {{ both(); }} }} }}
}}
machine Other [buffer = bag] {{ start state S {{ on e do {{ }} }} }}
machine Driver{c} {{
    start state S {{ entry {{ var t: machine; t = new Takes(); send t, e, this; {halt} }} }}
}}
spec Watch observes e {{ start state S {{ on e do {{ }} }} }}
machine Keeps{f} {{ start state S {{ defer e; }} }}
machine Own{d} {{ start state S {{ entry {{ receive {{ case e {{ }} }} }} }} }}
fun both() {{ one(); }}
fun one() {{ receive {{ case e {{ }} }} }}
"
        )
    };
    let queue = " [buffer = queue]";
    let old = program([""; 5], "");
    let (text, _) = migrated_with(&old, &Options::default());
    assert_eq!(text, program([queue, queue, "", queue, ""], ""));
    // Another machine may halt it, and then the order matters to every machine.
    let halt = "send t, halt;";
    let (text, _) = migrated_with(&program([""; 5], halt), &Options::default());
    assert_eq!(text, program([queue; 5], halt));
    let (text, _) = migrated_with(&program([""; 5], "raise halt;"), &Options::default());
    assert_eq!(text, program([queue, queue, "", queue, ""], "raise halt;"));
    let (text, _) = migrated(&old);
    assert_eq!(text, old);
}

const MODEL: &str = "event e: int;
event f;
spec One observes e { start state S { ignore e; } }
spec Two observes f { start state S { ignore f; } }
machine Server { start state S { ignore e; entry { raise f; } on f do { announce f; } } }
machine Client { start state S { entry { send new Server(), e, 1; } } }
machine Driver { start state S { entry { new Client(); } } }
";

#[track_caller]
fn check_tests(old: &str, new: &str) {
    check(&format!("{MODEL}{old}"), &format!("{MODEL}{new}"));
}

#[test]
fn tests_are_blocks() {
    check_tests(
        "test a [main=Driver]: { Driver, Client, Server };",
        "test a {\n  system { Driver, Client, Server };\n  main Driver;\n}",
    );
    check_tests(
        "test a [main = Driver]:\n  assert One, Two in\n  (union { Driver }, { Client, Server });",
        "test a {\n  system union { Driver }, { Client, Server };\n  main Driver;\n  check One, Two;\n}",
    );
    check_tests(
        "  // first\n  test a [main=Driver]: // why\n    (assert One in (assert Two in { Driver, Client, Server })); // end",
        "  // first\n  test a {\n    // why\n    system { Driver, Client, Server };\n    main Driver;\n    check One, Two;\n  } // end",
    );
}

#[test]
fn a_spec_on_a_part_of_the_system_stays_there() {
    check_tests(
        "test a [main=Driver]: union (assert One in { Client }), (assert Two in (union { Driver }, { Server }));",
        "test a {\n  system union { Client }, (union { Driver }, { Server });\n  main Driver;\n  check One in { Client };\n  check Two in union { Driver }, { Server };\n}",
    );
    check_tests(
        "test a [main=Driver]: assert Two in (union (assert One in { Client }), { Driver }, { Server });",
        "test a {\n  system union { Client }, { Driver }, { Server };\n  main Driver;\n  check Two;\n  check One in { Client };\n}",
    );
}

#[test]
fn modules_attach_no_specs() {
    check_tests(
        "module C = assert One in { Client };
module D = (union C, (assert Two in ({ Server })));
test a [main=Driver]: union D, { Driver };
test b [main=Driver]: assert Two in (union C, { Driver, Server });
module All = (assert One in { Driver, Client, Server });
test c [main=Driver]: All;
",
        "module C = { Client };
module D = union C, { Server };
test a {
  system union D, { Driver };
  main Driver;
  check One in { Client };
  check Two in { Server };
}
test b {
  system union C, { Driver, Server };
  main Driver;
  check Two;
  check One in { Client };
}
module All = { Driver, Client, Server };
test c {
  system All;
  main Driver;
  check One;
}
",
    );
}

#[test]
fn the_name_of_the_same_interface_goes_away() {
    check_tests(
        "module C = { Client -> Client, Server };\ntest a [main=Driver]: union C, { Driver -> Driver };",
        "module C = { Client, Server };\ntest a {\n  system union C, { Driver };\n  main Driver;\n}",
    );
}

#[test]
fn a_machine_in_the_place_of_another_is_replaced() {
    check_tests(
        "machine Fake { start state S { ignore e, f; } }
module C = { Client, Fake -> Server };
test a [main=Driver]: union C, { Driver };
test b [main=Driver]: { Driver, Fake -> Server, Client -> Client };
machine Fast { start state S { entry { announce e, 1; } } }
test c [main=Driver]: assert One in (union { Driver, Fast -> Client }, { Fake -> Server, Fast });
",
        "machine Fake { start state S { ignore e, f; } }
module C = replace Server with Fake in { Client, Server };
test a {
  system union C, { Driver };
  main Driver;
}
test b {
  system replace Server with Fake in { Driver, Server, Client };
  main Driver;
}
machine Fast { start state S { entry { announce e, 1; } } }
test c {
  system union replace Client with Fast in { Driver, Client }, replace Server with Fake in { Server, Fast };
  main Driver;
  check One;
}
",
    );
    // It does not take what the other one takes.
    let source = format!("{MODEL}module C = {{ Client -> Server }};\n");
    let (text, notes) = migrated(&source);
    assert_eq!(text, source);
    assert_eq!(notes, ["Client -> Server: P 4 has no `A -> I`"]);
    // `replace` wants the same type. Every machine takes `halt`.
    let module = "module M = { Main, Fake -> Real };\n";
    let any = "machine Real { start state S { entry (n: int) { } } }
machine Fake { start state S { entry (n: any) { } } }
machine Main { start state S { entry { new Real(1); } } }
";
    check_notes(
        &format!("{any}{module}"),
        &["Fake -> Real: P 4 has no `A -> I`"],
    );
    let halts = "machine Real { start state S { entry { receive { case halt { } } } } }
machine Fake { start state S { } }
machine Main { start state S { entry { new Real(); } } }
";
    check(
        &format!("{halts}{module}"),
        &format!("{halts}module M = replace Real with Fake in {{ Main, Real }};\n"),
    );
}

#[test]
fn global_params_are_constants_that_a_test_defines() {
    let model = |params: &str, tests: &str| {
        format!(
            "{params}
machine Main {{ start state S {{ entry {{ if (fast) {{ assert n < 9 && k < 9; }} }} }} }}
{tests}
"
        )
    };
    let old = model(
        "param n, k: int; // sizes\nparam fast : bool;",
        "test param (n in [1, 2], k in [3], fast in [true, false]) assume (n > 1 || !fast) pairwise a [main=Main]: { Main };
test param (fast in [true], k in [1, 2], n in [1]) (1 wise) b [main=Main]: { Main };
test param (fast in [ true ], k in [1, 2], n in [1]) assume n < k c [main=Main]: { Main };",
    );
    let new = model(
        "const n: int;\nconst k: int; // sizes\nconst fast: bool;",
        "test a(n_value: int in [1, 2], k_value: int in [3], fast_value: bool in [true, false]) where n_value > 1 || !fast_value cover 2 {
  system { Main };
  main Main;
  define n = n_value;
  define k = k_value;
  define fast = fast_value;
}
test b(fast_value: bool in [true], k_value: int in [1, 2], n_value: int in [1]) cover 1 {
  system { Main };
  main Main;
  define fast = fast_value;
  define k = k_value;
  define n = n_value;
}
test c(fast_value: bool in [ true ], k_value: int in [1, 2], n_value: int in [1]) where n_value < k_value {
  system { Main };
  main Main;
  define fast = fast_value;
  define k = k_value;
  define n = n_value;
}",
    );
    check(&old, &new);
}

#[test]
fn what_modules_cannot_say_any_more() {
    let source = "event eReq: int; event eResp; event eInternal;
interface IServer() receives eReq;
interface IClient() receives eResp;
interface IOther() receives eResp;
machine Server receives eReq, eInternal; sends eResp, eInternal; {
    start state S { on eReq do { send this, eInternal; } ignore eInternal; }
}
machine Client receives eResp; sends eReq; {
    start state S { entry { send new IServer(), eReq, 1; } ignore eResp; }
}
module A = hidee eInternal in { Server -> IServer };
module B = { Client -> IClient };
module C = rename IClient to IOther in B;
module D = hidei IServer in union A, B;
implementation Impl [main = Client]: main Client in (union A, B);
";
    let (text, notes) = migrated(source);
    assert_eq!(text, source);
    let expected = [
        "interface IServer() receives eReq;: P 4 has no `interface`",
        "interface IClient() receives eResp;: P 4 has no `interface`",
        "interface IOther() receives eResp;: P 4 has no `interface`",
        "hidee eInternal in { Server -> IServer }: P 4 cannot hide events or machines",
        "Server -> IServer: P 4 has no `A -> I`",
        "Client -> IClient: P 4 has no `A -> I`",
        "rename IClient to IOther in B: P 4 has no `rename` for modules",
        "hidei IServer in union A, B: P 4 cannot hide events or machines",
        "implementation Impl [main = Client]: main Client in (union A, B);: P 4 has no `implementation`",
    ];
    assert_eq!(notes, expected);
}

#[test]
fn an_open_test_keeps_its_form() {
    let options = Options {
        open_tests: BTreeSet::from(["a".to_string()]),
        ..Options::default()
    };
    let source = "machine Main { start state S { } }\ntest a [main=Main]: { Main };";
    let (text, notes) = migrated_with(source, &options);
    assert_eq!(text, source);
    assert_eq!(
        notes,
        ["a: a test has to define what the model leaves open"]
    );
}

#[test]
fn a_test_with_a_block_only_changes_inside() {
    check(
        "pure f(s: seq[int]): int;
machine Main(n: int) { start state S { entry { assert f([n]) > 0; } } }
test a(k: int in [1, 2]) where k > 1 {
  system { Main }; main Main(sizeof([k]));
  define f(s) = sizeof(s);
  reachable at: exists (m: Main) :: sizeof([m.n]) == 1;
}
",
        "pure f(s: seq[int]): int;
machine Main(n: int) { start state S { entry { assert f([n]) > 0; } } }
test a(k: int in [1, 2]) where k > 1 {
  system { Main }; main Main([k].size());
  define f(s) = s.size();
  reachable at: exists (m: Main) :: [m.n].size() == 1;
}
",
    );
}

#[test]
fn choices_of_a_number_are_counted() {
    let source = "machine Main { var s: seq[int]; var n: int; start state S { entry {
    n = choose(3); n = choose(s) + choose({1, 2}); if (choose()) { n = choose(n + 1); } } } }";
    let mut sm = SourceMap::new();
    let file = sm.add_file("M.p", source.to_string());
    let files = [p_syntax::parse(file, source).file];
    let (program, _) = p_sema::analyze(&sm, &files, true);
    let choices = migrate(&sm, &files, &program, &Options::default()).number_choices;
    let texts: Vec<&str> = (choices.iter())
        .map(|s| &source[s.start as usize..s.end as usize])
        .collect();
    assert_eq!(texts, ["choose(3)", "choose(n + 1)"]);
}

#[test]
fn a_model_in_the_new_syntax_stays() {
    let source = "event e: (int, bool);
const LIMIT = 3;
machine Main(n: int) [buffer = perSender] {
  var s: seq[int]; var m: map[int, int]; var best: option[int];
  start state S {
    entry {
      for (i in 0 ..< n) { s.append(i); }
      for (k, v in m) { print f\"{k} {v}\"; }
      send this, e, (s.size(), k in m);
      switch (n) { case 1 { best = none; } default { best = 1; } }
    }
    on idle do { }
    on e do (p) { receive { case e { } } }
  }
}
"
    .replace("k in m)", "1 in m)");
    let (text, notes) = migrated_with(&source, &Options::default());
    assert_eq!(text, source);
    assert!(notes.is_empty(), "{notes:?}");
}

#[test]
fn line_ends_of_windows() {
    check(
        "machine Main { var s: seq[int];\r\n  start state S { entry {\r\n    var i: int;\r\n    foreach (i in s) {\r\n      s += (0, i);\r\n    }\r\n  } } }\r\ntest t [main=Main]: { Main };\r\n",
        "machine Main { var s: seq[int];\r\n  start state S { entry {\r\n    for (i in s) {\r\n      s.insert(0, i);\r\n    }\r\n  } } }\r\ntest t {\n  system { Main };\n  main Main;\n}\r\n",
    );
}

#[test]
fn the_page_about_migrating_is_right() {
    let page = include_str!("../../../Docs/p4-rust/MIGRATING.md");
    let blocks: Vec<&str> = page.split("```p\n").skip(1).collect();
    let [old, new] = blocks[..] else {
        panic!("the page has one old and one new model");
    };
    let model = |block: &'static str| block.split("```").next().unwrap();
    let (text, notes) = migrated_with(
        model(old),
        &Options {
            keep_queues: true,
            ..Options::default()
        },
    );
    assert_eq!(text, model(new));
    assert!(notes.is_empty(), "{notes:?}");
}

#[test]
fn lists_of_modules_keep_their_parentheses() {
    check_tests(
        "machine Fake { start state S { ignore e, f; } }
module unionOf = { Client };
module A = compose (replace Server with Fake in union { Server }, { Driver }), (assert One in unionOf);
module B = union (assert One in (compose { Server }, unionOf)), { Driver };
module C = union (assert One in { Client }), ({ Server }), { Driver };
module D = compose (replace Server with Fake in (union { Server }, { Driver })), (assert One in unionOf);
",
        "machine Fake { start state S { ignore e, f; } }
module unionOf = { Client };
module A = compose (replace Server with Fake in union { Server }, { Driver }), unionOf;
module B = union (compose { Server }, unionOf), { Driver };
module C = union { Client }, { Server }, { Driver };
module D = compose replace Server with Fake in (union { Server }, { Driver }), unionOf;
",
    );
}

#[test]
fn modules_can_be_in_another_file() {
    let modules = "// Some lines, so that the places in this file are not those in the other one.
module Watched = assert One in (union { Server }, { Client });
module All = union Watched, { Driver };
";
    let test = "test t [main=Driver]: All;\n";
    let mut sm = SourceMap::new();
    let mut files = Vec::new();
    for (name, text) in [("M.p", MODEL), ("T.p", test), ("N.p", modules)] {
        let file = sm.add_file(name, text.to_string());
        files.push(p_syntax::parse(file, text).file);
    }
    let (program, errors) = p_sema::analyze(&sm, &files, true);
    assert!(!errors.has_errors(), "{:#?}", errors.diagnostics);
    let options = Options {
        keep_queues: false,
        ..Options::default()
    };
    let new = migrate(&sm, &files, &program, &options);
    let texts: Vec<&str> = new.texts.iter().map(|(_, text)| text.as_str()).collect();
    let new_test = "test t {
  system All;
  main Driver;
  check One in union { Server }, { Client };
}
";
    let new_modules = modules.replace(
        "assert One in (union { Server }, { Client })",
        "union { Server }, { Client }",
    );
    assert_eq!(texts, [new_test, &new_modules]);

    let open_tests = BTreeSet::from(["t".to_string()]);
    let new = migrate(
        &sm,
        &files,
        &program,
        &Options {
            open_tests,
            ..options
        },
    );
    let text = "test t [main=Driver]: (union (assert One in (union { Server }, { Client })), { Driver });\n";
    assert_eq!(new.texts[0].1, text);
}

#[test]
fn a_type_in_a_removed_declaration_does_not_matter() {
    check_code(
        "var one: (int); var ones: seq[(int)]; ones += (0, (n,)); foreach (one in ones) { n = one.0; }",
        "var ones: seq[int]; ones.insert(0, n); for (one in ones) { n = one; }",
    );
}

#[test]
fn what_stands_around_a_removed_declaration_stays() {
    check_code(
        "if (b) { var i: int;
            foreach (i in s) { n = i; }
            var k: int; // about k
            foreach (k in s) { n = k; }
        }",
        "if (b) { 
            for (i in s) { n = i; }
            // about k
            for (k in s) { n = k; }
        }",
    );
    check_code("s += (0, n /* last */);", "s.insert(0, n); /* last */");
    check_code("n = sizeof(s /* all */);", "n = s.size() /* all */;");
    check_code("s += (/* zero */0, n);", "s.insert( /* zero */ 0, n);");
}

#[test]
fn a_loop_whose_collection_reads_the_variable_needs_the_copy() {
    // In the second round of `while`, `[i]` is the last element of the first one.
    check_code(
        "var i: int; while ($) { foreach (i in [i + 1]) { print \"\"; } }",
        "var i: int; while ($) { for (i_2 in [i + 1]) { i = i_2; print \"\"; } }",
    );
    // Only the first round matters without a loop around it.
    check_code(
        "var i: int; foreach (i in [i + 1]) { print \"\"; }",
        "var i: int; for (i_2 in [i + 1]) { print \"\"; }",
    );
    // The read is in the outer one of two loops around it.
    check_code(
        "var i: int; while ($) { n = i; while ($) { foreach (i in s) { print \"\"; } } }",
        "var i: int; while ($) { n = i; while ($) { for (i_2 in s) { i = i_2; print \"\"; } } }",
    );
}

#[test]
fn a_loop_variable_cannot_hide_an_event() {
    let model = |declared: &str, code: &str| {
        format!("{declared} machine Main {{ start state S {{ entry {{ {code} }} }} }}")
    };
    let old = "var k: int; foreach (k in [1]) { print \"\"; }";
    let new = "for (k_2 in [1]) { print \"\"; }";
    for declared in ["event k;", "enum K { k }"] {
        check(&model(declared, old), &model(declared, new));
    }
}

#[test]
fn parentheses_around_arguments_belong_to_them() {
    check_code("send this, e, ((1)), 2;", "send this, e, (((1)), 2);");
    check_code("raise (empty), null;", "raise (empty);");
    check_code("announce ((empty)), null;", "announce ((empty));");
    check_code(
        "t = format(\"{0}\", n /* one */ + 1);",
        "t = f\"{n + 1}\" /* one */;",
    );
    check_code("var k,   l: int;", "var k,   l: int;");
}

#[test]
fn new_names_are_new_in_all_files() {
    let code = "fun f(): int { var i: int; foreach (i in [1]) { } i = 1; return i; }";
    let mut sm = SourceMap::new();
    let mut files = Vec::new();
    for (name, text) in [("A.p", code), ("B.p", "event i_2;")] {
        let file = sm.add_file(name, text.to_string());
        files.push(p_syntax::parse(file, text).file);
    }
    let (program, _) = p_sema::analyze(&sm, &files, true);
    let new = migrate(&sm, &files, &program, &Options::default());
    let text = "fun f(): int { var i: int; for (i_3 in [1]) { } i = 1; return i; }";
    assert_eq!(new.texts.len(), 1);
    assert_eq!(new.texts[0].1, text);
}

#[test]
fn a_loop_that_changes_a_part_of_its_variable_copies_it() {
    let old = "var q: tPair; var l: seq[int]; foreach (q in [p]) { q.a = 1; }\n\
               foreach (l in ss) { l[0] = 1; }";
    let new = "var q: tPair; var l: seq[int]; for (q_2 in [p]) { q = q_2; q.a = 1; }\n\
               for (l_2 in ss) { l = l_2; l[0] = 1; }";
    check_code(old, new);
}

#[test]
fn a_loop_in_a_branch_and_a_value_that_only_one_branch_sets() {
    check_code(
        "var i: int; if (b) { } else { foreach (i in s) { n = i; } }",
        "if (b) { } else { for (i in s) { n = i; } }",
    );
    check_code(
        "var i: int; foreach (i in s) { } if (b) i = 1; n = i;",
        "var i: int; for (i_2 in s) { i = i_2;  } if (b) i = 1; n = i;",
    );
    check_code(
        "var k: int = sizeof(s); n = k;",
        "var k: int = s.size(); n = k;",
    );
}

#[test]
fn a_new_name_of_a_loop_variable_is_in_code_that_moves() {
    check_code(
        "var i: int; foreach (i in u) { t = format(\"{0}\", i); s += (sizeof(s), i); send this, e, i, 2; }\ni = 1; n = i;",
        "var i: int; for (i_2 in u) { t = f\"{i_2}\"; s.append(i_2); send this, e, (i_2, 2); }\ni = 1; n = i;",
    );
}

#[test]
fn a_called_function_can_change_a_field_but_not_a_part_of_a_local_variable() {
    let model = |code: &str| {
        format!(
            "machine Main {{ var r: (s: seq[int]);
    start state S {{ entry {{ var q: (s: seq[int]); {code} }} }}
    fun next(): int {{ r = default((s: seq[int])); return 1; }}
}}
"
        )
    };
    let old = "q.s += (sizeof(q.s), next()); r.s += (sizeof(r.s), next());";
    let new = "q.s.append(next()); r.s.insert(r.s.size(), next());";
    check(&model(old), &model(new));
}

#[test]
fn loop_invariants_change_too() {
    check_code(
        "var i: int; foreach (i in s) invariant sizeof(s) > 0; { }",
        "for (i in s) invariant s.size() > 0; { }",
    );
}

#[test]
fn keys_of_a_computed_map() {
    check_code(
        "var x: any; b = n in keys(x as map[int, int]);",
        "var x: any; b = n in (x as map[int, int]);",
    );
}

#[test]
fn unnamed_tuples_with_one_part_inside_of_types() {
    check_code(
        "var x: map[(int), (int)]; var y: (a: (int), b: int); var z: option[(int)]; var w: set[(int)];",
        "var x: map[int, int]; var y: (a: int, b: int); var z: option[int]; var w: set[int];",
    );
}

#[test]
fn old_forms_in_new_ones() {
    check_code("t = f\"{sizeof(s)}\";", "t = f\"{s.size()}\";");
    check_code(
        "var x: any; x = n + 1 as any;",
        "var x: any; x = (n + 1) as any;",
    );
}

#[test]
fn the_size_of_another_part_is_not_the_end() {
    let model = |code: &str| {
        format!(
            "machine Main {{ var r: (a: seq[int], b: seq[int]); var q: (seq[int], seq[int]);
    start state S {{ entry {{ {code} }} }}
}}
"
        )
    };
    let old = "r.a += (sizeof(r.b), 1); r.a += (sizeof(r.a), 1); q.0 += (sizeof(q.1), 1); q.0 += (sizeof(q.0), 1);";
    let new = "r.a.insert(r.b.size(), 1); r.a.append(1); q.0.insert(q.1.size(), 1); q.0.append(1);";
    check(&model(old), &model(new));
    check_code("s += (sizeof(u), n);", "s.insert(u.size(), n);");
    check_code(
        "ms[1] += (sizeof(ss[1]), n);",
        "ms[1].insert(ss[1].size(), n);",
    );
}

#[test]
fn queries_and_formulas_change_inside() {
    check_code(
        "s = [k for k in s if k < sizeof(s)]; b = n in {k for k in keys(m)};",
        "s = [k for k in s if k < s.size()]; b = n in {k for k in m.keys()};",
    );
    check_code(
        "assert forall (k in keys(m)) :: k > sizeof(s);",
        "assert forall (k in m.keys()) :: k > s.size();",
    );
    check(
        "machine Main { start state S { } }\ninvariant one: forall (x: (int), y: int) :: x == x && y == y;\n",
        "machine Main { start state S { } }\ninvariant one: forall (x: int, y: int) :: x == x && y == y;\n",
    );
}

#[test]
fn old_forms_in_all_kinds_of_declarations() {
    check(
        "type tMany = seq[(int)];
event e: seq[(int)]; event idle_;
const EMPTY: seq[(int)] = [];
const LIMIT = sizeof([1, 2]);
pure same(s: seq[(int)]): seq[(int)] = s;
pure last(s: seq[int]): int = s[sizeof(s) - 1];
fun twice(n: seq[(int)]): seq[(int)] { return n; }
fun one(s: seq[int]) return (all: seq[(int)]);
    requires sizeof(s) > 0;
    ensures sizeof(all) <= sizeof(s);
machine Main {
    var log: seq[(int)]; var k: int; ghost var old: set[(int)];
    start state S {
        exit { k = sizeof(log); }
        on e do (s: seq[(int)]) { k = sizeof(s); }
        action more when sizeof(log) < 3 { var i: (int); foreach (i in log) { } }
    }
    fun size(): int { return sizeof(log); }
}
spec Few observes e { start state S { on e do (s: seq[(int)]) { assert sizeof(s) < 9; } } }
init sizeof([1]) == 1;
axiom short: forall (s: seq[int]) :: sizeof(s) >= 0;
axiom forall (s: seq[int]) :: sizeof(s) >= 0;
invariant all_: forall (m: Main) :: sizeof(m.log) >= 0;
",
        "type tMany = seq[int];
event e: seq[int]; event idle_;
const EMPTY: seq[int] = [];
const LIMIT = [1, 2].size();
pure same(s: seq[int]): seq[int] = s;
pure last(s: seq[int]): int = s[s.size() - 1];
fun twice(n: seq[int]): seq[int] { return n; }
fun one(s: seq[int]) return (all: seq[int]);
    requires s.size() > 0;
    ensures all.size() <= s.size();
machine Main {
    var log: seq[int]; var k: int; ghost var old: set[int];
    start state S {
        exit { k = log.size(); }
        on e do (s: seq[int]) { k = s.size(); }
        action more when log.size() < 3 { for (i in log) { } }
    }
    fun size(): int { return log.size(); }
}
spec Few observes e { start state S { on e do (s: seq[int]) { assert s.size() < 9; } } }
init [1].size() == 1;
axiom short: forall (s: seq[int]) :: s.size() >= 0;
axiom axiom_1: forall (s: seq[int]) :: s.size() >= 0;
invariant all_: forall (m: Main) :: m.log.size() >= 0;
",
    );
}

#[test]
fn a_part_of_the_system_can_have_old_forms() {
    let source = "event e; interface I() receives e;
spec One observes e { start state S { ignore e; } }
machine Server receives e; { start state S { on e do { announce e; } } }
machine Main { start state S { entry { send new I(), e; } } }
test t { system { Main, Server -> I }; main Main; check One in { Server -> I }; }
";
    let interface = "interface I() receives e;: P 4 has no `interface`";
    let bound = "Server -> I: P 4 has no `A -> I`";
    check_notes(source, &[interface, bound, bound]);
}

#[test]
fn comments_in_the_modules_of_a_test() {
    check_tests(
        "test a [main=Driver]: { Driver, /* and */ Client, Server };\n",
        "test a {\n  system { Driver, /* and */ Client, Server };\n  main Driver;\n}\n",
    );
    check_tests(
        "test b [main=Driver]: assert One in { Driver, /* and */ Client, Server };\n",
        "test b {\n  system { Driver, /* and */ Client, Server };\n  main Driver;\n  check One;\n}\n",
    );
    check_tests(
        "test c /* c */ [main=Driver]: union { Driver }, assert /* c */ One in { Client, // all\n Server };\n",
        "test c {\n  /* c */\n  /* c */\n  system union { Driver }, { Client, // all\n Server };\n  main \
         Driver;\n  check One in { Client, Server };\n}\n",
    );
    check_tests(
        "test d /* c */ [main=Driver]: { Driver, /* c */ Client, Server };\n",
        "test d {\n  /* c */\n  system { Driver, /* c */ Client, Server };\n  main Driver;\n}\n",
    );
}

#[test]
fn old_forms_in_lists_of_modules() {
    let source = "event e; interface I() receives e;
machine Server receives e; { start state S { ignore e; } }
machine Main { start state S { entry { send new I(), e; } } }
module Both = union { Main }, { Server -> I };
";
    let interface = "interface I() receives e;: P 4 has no `interface`";
    check_notes(source, &[interface, "Server -> I: P 4 has no `A -> I`"]);
}

#[test]
fn what_needs_no_change_keeps_its_spaces() {
    check_code(
        "var a,b: int; var i , k: int; foreach (i in s) { a = b; } k = a;",
        "var a,b: int; var k: int; for (i in s) { a = b; } k = a;",
    );
    check_code("send this, e, ( n ), 2;", "send this, e, (( n ), 2);");
    let source = "machine Main { var n: int; start state S { } }
init -1 < 0 && forall (m: Main) :: m.n == 0;
";
    check(source, source);
}
