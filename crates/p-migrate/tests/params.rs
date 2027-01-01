#![forbid(unsafe_code)]
//! The payload of a start state becomes parameters of the machine.

use support::{check, migrated};

mod support;

/// `fields` and `entry` are of a machine that `Main` creates with `new Node({args})`.
fn model(params: &str, fields: &str, entry: &str, rest: &str, args: &str) -> String {
    format!(
        "type tSetup = (peer: machine, n: int);
event e: int;
machine Node{params} {{{fields}
    start state Init {{
        {entry}
        ignore e;
    }}{rest}
}}
machine Main {{
    var setup: tSetup; var both: (one: tSetup, two: tSetup);
    start state S {{ entry {{ new Node({args}); }} ignore e; }}
    fun make(): tSetup {{ return setup; }}
}}
"
    )
}

/// The same, with the rest of the old and the new machine.
#[track_caller]
fn check_node(old: [&str; 3], new: [&str; 4]) {
    let [fields, entry, args] = old;
    let old = model("", fields, entry, "", args);
    let [params, fields, entry, args] = new;
    check(&old, &model(params, fields, entry, "", args));
}

#[test]
fn each_part_of_a_record_is_a_parameter() {
    check_node(
        [
            "",
            "entry (x: (peer: machine, n: int)) { send x.peer, e, x.n + x.n; }",
            "(peer = this, n = 3)",
        ],
        [
            "(peer: machine, n: int)",
            "",
            "entry { send peer, e, n + n; }",
            "peer = this, n = 3",
        ],
    );
    // A `type`, and a payload that is a variable or a part of one.
    let entry = "entry (setup: tSetup) { send setup.peer, e, setup.n; }";
    let new = "entry { send peer, e, n; }";
    let params = "(peer: machine, n: int)";
    for of in ["setup", "both.one", "both.two"] {
        let args = format!("peer = {of}.peer, n = {of}.n");
        check_node(["", entry, of], [params, "", new, &args]);
    }
    // The values stay as they are, and in their order.
    check_node(
        ["", entry, "(peer = new Main(), n = (1 + 2) * 3)"],
        [params, "", new, "peer = new Main(), n = (1 + 2) * 3"],
    );
    for (old, args) in [
        ("((peer = (this), n = (3)))", "peer = (this), n = (3)"),
        (
            "(peer = (this), n = ((1) + (2)))",
            "peer = (this), n = ((1) + (2))",
        ),
        ("(setup)", "peer = setup.peer, n = setup.n"),
    ] {
        check_node(["", entry, old], [params, "", new, args]);
    }
    let pair = ["", "entry (x: (machine, int)) { send x.0, e, x.1; }"];
    let [params, new] = ["(x_0: machine, x_1: int)", "entry { send x_0, e, x_1; }"];
    for (old, args) in [
        ("((this), (3))", "(this), (3)"),
        ("(((this), 3))", "(this), 3"),
        ("(this), (3)", "(this), (3)"),
    ] {
        check_node([pair[0], pair[1], old], [params, "", new, args]);
    }
}

#[test]
fn a_field_that_keeps_a_part_is_the_parameter() {
    check_node(
        [
            "\n    var to_: machine;\n    var count, other: int;",
            "entry (x: tSetup) {
            to_ = x.peer;
            count = x.n;
            other = x.n + count;
            send x.peer, e, x.n;
        }",
            "(peer = this, n = 3)",
        ],
        [
            "(to_: machine, count: int)",
            "\n    var other: int;",
            "entry {
            other = count + count;
            send to_, e, count;
        }",
            "to_ = this, count = 3",
        ],
    );
    // Two fields for one part, and one field for two parts.
    check_node(
        [
            "\n    var a, b: int;",
            "entry (x: tSetup) { a = x.n; b = x.n; }",
            "setup",
        ],
        [
            "(peer: machine, a: int)",
            "\n    var b: int;",
            "entry { b = a; }",
            "peer = setup.peer, a = setup.n",
        ],
    );
    check(
        "machine Node { var a: int; start state S { entry (x: (n: int, k: int)) { a = x.n; a = x.k; } } }",
        "machine Node(n: int, k: int) { var a: int; start state S { entry { a = n; a = k; } } }",
    );
}

/// The field `n` stays, so the parameter needs another name.
#[test]
fn a_field_with_a_life_of_its_own_stays() {
    let stays = |field: &str, entry: &str, new_entry: &str, rest: &str| {
        let entry = format!("entry (x: tSetup) {{ {entry} }}");
        let old = model("", field, &entry, rest, "setup");
        let new_entry = format!("entry {{ {new_entry} }}");
        let params = "(peer: machine, start_n: int)";
        let args = "peer = setup.peer, start_n = setup.n";
        check(&old, &model(params, field, &new_entry, rest, args));
    };
    let field = " var n: int;";
    let (copy, new) = ("n = x.n;", "n = start_n;");
    // It changes later, in the entry code or elsewhere.
    stays(field, "n = x.n; n = n + 1;", "n = start_n; n = n + 1;", "");
    for rest in [
        " fun more() { n = n + 1; }",
        " state T { entry { n = 0; } }",
        " state T { exit { n = 0; } }",
        " state T { on e do (k: int) { n = k; } }",
        " state T { on e goto T with (k: int) { n = k; } }",
        " state T { action more when n < 3 { n = n + 1; } }",
        " state T { entry { receive { case e: (k: int) { n = k; } } } }",
    ] {
        let new_rest = rest.replace("case e:", "case e");
        let old = model(
            "",
            field,
            &format!("entry (x: tSetup) {{ {copy} }}"),
            rest,
            "setup",
        );
        let args = "peer = setup.peer, start_n = setup.n";
        let entry = format!("entry {{ {new} }}");
        check(
            &old,
            &model(
                "(peer: machine, start_n: int)",
                field,
                &entry,
                &new_rest,
                args,
            ),
        );
    }
    // A variable of the entry code is no field.
    check(
        "machine Node { start state S { entry (x: (n: int)) { var k: int; k = x.n; assert k > 0; } } }",
        "machine Node(n: int) { start state S { entry { var k: int; k = n; assert k > 0; } } }",
    );
    // It has another value before, or something may look at it.
    stays(" var n: int = 4;", copy, new, "");
    stays(" var n: any;", copy, new, "");
    stays(
        field,
        "send this, e, n; n = x.n;",
        "send this, e, n; n = start_n;",
        "",
    );
    let look = " fun look() { send this, e, n; }";
    stays(field, "look(); n = x.n;", "look(); n = start_n;", look);
    stays(
        field,
        "if ($) { return; } n = x.n;",
        "if ($) { return; } n = start_n;",
        "",
    );
    for end in ["goto T;", "raise e, 1;", "receive { case e (k: int) { } }"] {
        let [old, new] = ["x.n", "start_n"].map(|n| format!("if ($) {{ {end} }} n = {n};"));
        stays(field, &old, &new, " state T { }");
    }
    stays(" ghost var n: int;", copy, new, "");
    stays(field, "if ($) { n = x.n; }", "if ($) { n = start_n; }", "");
    stays(field, "n = x.n * 2;", "n = start_n * 2;", "");
    // So does a variable of the entry code.
    let main =
        |args: &str| format!("machine Main {{ start state S {{ entry {{ new A({args}); }} }} }}");
    check(
        &format!(
            "machine A {{ start state S {{ entry (x: (n: int, k: int)) {{ var n: int; n = x.n; assert n < x.k; }} }} }}
{}",
            main("(n = 1, k = 2)")
        ),
        &format!(
            "machine A(start_n: int, k: int) {{ start state S {{ entry {{ var n: int; n = start_n; assert n < k; }} }} }}
{}",
            main("start_n = 1, k = 2")
        ),
    );
}

#[test]
fn a_field_that_gets_or_loses_elements_stays() {
    for change in [
        "n = q.popFront();",
        "n = q.popBack();",
        "q.append(1);",
        "q.removeAt(0);",
        "q[0] = 1;",
    ] {
        let model = |params: &str, entry: &str| {
            format!(
                "machine Node{params} {{ var q: seq[int]; var n: int; start state S {{ {entry} }}
    fun next() {{ {change} }} }}"
            )
        };
        check(
            &model("", "entry (x: (s: seq[int])) { q = x.s; }"),
            &model("(s: seq[int])", "entry { q = s; }"),
        );
    }
}

#[test]
fn a_parameter_takes_no_name_from_something_else() {
    let args = "(peer = this, n = 3)";
    let old = |rest: &str, entry: &str| model("", "", entry, rest, args);
    let entry = "entry (x: tSetup) { send x.peer, e, x.n; }";
    let renamed = |rest: &str| {
        let entry = "entry { send peer, e, start_n; }";
        model(
            "(peer: machine, start_n: int)",
            "",
            entry,
            rest,
            "peer = this, start_n = 3",
        )
    };
    for rest in [
        " fun n() { } fun m() { n(); }",
        " fun m() { var n: int; n = 1; }",
    ] {
        check(&old(rest, entry), &renamed(rest));
    }
    let constant = "param n: int;\n";
    let new = format!("const n: int;\n{}", renamed(""));
    check(&format!("{constant}{}", old("", entry)), &new);
    let constant = "const n = 4;\n";
    check(
        &format!("{constant}{}", old("", entry)),
        &format!("{constant}{}", renamed("")),
    );
    let event = "event n;\n";
    let rest = " fun m() { raise n; }";
    check(
        &format!("{event}{}", old(rest, entry)),
        &format!("{event}{}", renamed(rest)),
    );
    // The parameter of another handler hides it only there.
    let rest = " state T { on e do (n: int) { send this, e, n; } }";
    let new = model(
        "(peer: machine, n: int)",
        "",
        "entry { send peer, e, n; }",
        rest,
        "peer = this, n = 3",
    );
    check(&old(rest, entry), &new);
    check(
        "event e: int;
machine Node { state T { on e do (n: int) { } } start state S { entry (x: (n: int)) { assert x.n > 0; } } }",
        "event e: int;
machine Node(n: int) { state T { on e do (n: int) { } } start state S { entry { assert n > 0; } } }",
    );
    // One that hides it where the payload is read.
    let inner = "entry (x: tSetup) { receive { case e: (n: int) { send x.peer, e, x.n + n; } } }";
    let new = "entry { receive { case e (n: int) { send peer, e, start_n + n; } } }";
    let new = model(
        "(peer: machine, start_n: int)",
        "",
        new,
        "",
        "peer = this, start_n = 3",
    );
    check(&old("", inner), &new);
    // `start_n` has a meaning, too.
    let rest = " fun n() { } fun m() { n(); start_n(); } fun start_n() { }";
    let new = renamed(rest)
        .replace("start_n: int", "start_n_2: int")
        .replace("e, start_n;", "e, start_n_2;");
    check(
        &old(rest, entry),
        &new.replace("start_n = 3", "start_n_2 = 3"),
    );
}

#[test]
fn a_field_that_is_hidden_in_the_entry_code_stays() {
    let old = "event e: int;
machine Node { var a: int; start state S { entry (x: (n: int)) { a = x.n; receive { case e: (a: int) { send this, e, a + x.n; } } } } }";
    let new = "event e: int;
machine Node(n: int) { var a: int; start state S { entry { a = n; receive { case e (a: int) { send this, e, a + n; } } } } }";
    check(old, new);
}

#[test]
fn a_payload_that_is_used_as_one_value_is_one_parameter() {
    check_node(
        [
            "",
            "entry (x: tSetup) { send x.peer, e, x.n; goto Next, x; } } state Next { entry (y: tSetup) { }",
            "setup",
        ],
        [
            "(x: tSetup)",
            "",
            "entry { send x.peer, e, x.n; goto Next, x; } } state Next { entry (y: tSetup) { }",
            "setup",
        ],
    );
    // `make()` runs once.
    check_node(
        ["", "entry (x: tSetup) { send x.peer, e, x.n; }", "make()"],
        [
            "(x: tSetup)",
            "",
            "entry { send x.peer, e, x.n; }",
            "make()",
        ],
    );
    check(
        "machine Node { var all: set[machine]; start state S { entry (x: set[machine]) { all = x; assert this in x; } } }
machine Main { start state S { entry { new Node({this}); } } }",
        "machine Node(all: set[machine]) { start state S { entry { assert this in all; } } }
machine Main { start state S { entry { new Node({this}); } } }",
    );
    // The entry code has a variable for a payload that it changes.
    check_node(
        ["", "entry (x: tSetup) { x.n = x.n + 1; }", "setup"],
        [
            "(start_x: tSetup)",
            "",
            "entry { var x: tSetup = start_x; x.n = x.n + 1; }",
            "setup",
        ],
    );
    check(
        "machine Node { start state S { entry (x: int) {
            var y: int;
            x = x + y;
        } } }",
        "machine Node(start_x: int) { start state S { entry {
            var x: int = start_x;
            var y: int;
            x = x + y;
        } } }",
    );
}

#[test]
fn tuples_have_no_names_for_their_parts() {
    check(
        "machine Node { var k: int; start state S { entry (x: (int, machine)) { k = x.0; assert x.1 != this; } } }
machine Main { var v: (int, machine); start state S { entry { new Node(1, this); new Node((2, this)); new Node(v); } } }",
        "machine Node(k: int, x_1: machine) { start state S { entry { assert x_1 != this; } } }
machine Main { var v: (int, machine); start state S { entry { new Node(1, this); new Node(2, this); new Node(v.0, v.1); } } }",
    );
    // One part is just this part.
    check(
        "machine Node { var k: int; start state S { entry (x: (int)) { k = x.0; assert x.0 > 0; } } }
machine Main { start state S { entry { new Node((1,)); } } }",
        "machine Node(k: int) { start state S { entry { assert k > 0; } } }
machine Main { start state S { entry { new Node(1); } } }",
    );
    // Together, the parts are one value.
    check(
        "machine Node { start state S { entry (x: (int, int)) { print format(\"{0}\", x); } } }
machine Main { start state S { entry { new Node(1, 2); } } }",
        "machine Node(x: (int, int)) { start state S { entry { print f\"{x}\"; } } }
machine Main { start state S { entry { new Node((1, 2)); } } }",
    );
}

#[test]
fn types_keep_their_names() {
    check(
        "type tLog = seq[(int)]; type tAll = tSetup; type tSetup = (log: tLog, m: map[int, (int)], o: option[int], r: (a: int, b: (int, set[int])));
machine Node { start state S { entry (x: tAll) { assert x.log == x.log; } } }",
        "type tLog = seq[int]; type tAll = tSetup; type tSetup = (log: tLog, m: map[int, int], o: option[int], r: (a: int, b: (int, set[int])));
machine Node(log: tLog, m: map[int, int], o: option[int], r: (a: int, b: (int, set[int]))) { start state S { entry { assert log == log; } } }",
    );
}

#[test]
fn a_function_can_be_the_entry_code() {
    check_node(
        [
            "",
            "entry Begin;\n        ignore e; } fun Begin(x: tSetup) { send x.peer, e, x.n; } state T {",
            "setup",
        ],
        [
            "(peer: machine, n: int)",
            "",
            "entry Begin;\n        ignore e; } fun Begin() { send peer, e, n; } state T {",
            "peer = setup.peer, n = setup.n",
        ],
    );
    // Something else calls it.
    let rest =
        " fun Begin(x: tSetup) { send x.peer, e, x.n; } fun again() { Begin(default(tSetup)); }";
    let old = model("", "", "entry Begin;", rest, "setup");
    check(
        &old,
        &model("(x: tSetup)", "", "entry { Begin(x); }", rest, "setup"),
    );
}

#[test]
fn a_start_state_that_code_goes_to_gets_one_in_front() {
    check(
        "event e;
machine Node { var Start: int;
    start state S {
        entry (x: int) { if (x > 0) { goto S, x - 1; } }
    }
}
machine Other { start state S { entry (x: int) { goto S, x; } } }",
        "event e;
machine Node(x: int) { var Start: int;
    start state Start_2 { entry { goto S, x; } }
    state S {
        entry (x: int) { if (x > 0) { goto S, x - 1; } }
    }
}
machine Other(x: int) { start state Start_2 { entry { goto S, x; } }
state S { entry (x: int) { goto S, x; } } }",
    );
}

#[test]
fn a_question_about_the_start_state_does_not_go_there() {
    check(
        "machine Node { start state S { entry (x: int) { assert x > 0; assert this is S; } } }",
        "machine Node(x: int) { start state S { entry { assert x > 0; assert this is S; } } }",
    );
}

#[test]
fn machines_that_replace_each_other_have_the_same_parameters() {
    let main = "machine Main { start state S { entry { new A((n = 1, k = 2)); } } }\n";
    let new_main = "machine Main { start state S { entry { new A(n = 1, k = 2); } } }\n";
    let modules = "module M = { Main, B -> A };\n";
    let new_modules = "module M = replace A with B in { Main, A };\n";
    // No names of fields, as they are not the same.
    check(
        &format!(
            "machine A {{ var a: int; start state S {{ entry (x: (n: int, k: int)) {{ a = x.n; }} }} }}
machine B {{ var b: int; start state S {{ entry (y: (n: int, k: int)) {{ b = y.k; }} }} }}
{main}{modules}"
        ),
        &format!(
            "machine A(n: int, k: int) {{ var a: int; start state S {{ entry {{ a = n; }} }} }}
machine B(n: int, k: int) {{ var b: int; start state S {{ entry {{ b = k; }} }} }}
{new_main}{new_modules}"
        ),
    );
    // `B` needs all of it, and the name in `A` is taken in `B`.
    check(
        "machine A { start state S { entry (x: int) { assert x > 0; } } }
machine B { var x: int; start state S { entry (y: int) { x = y + 1; } } }
machine Main { start state S { entry { new A(1); } } }
module M = replace A with B in { Main, A };
",
        "machine A(y: int) { start state S { entry { assert y > 0; } } }
machine B(y: int) { var x: int; start state S { entry { x = y + 1; } } }
machine Main { start state S { entry { new A(1); } } }
module M = replace A with B in { Main, A };
",
    );
    check(
        "machine A { start state S { entry (x: (n: int, k: int)) { assert x.n > 0; } } }
machine B { start state S { entry (y: (n: int, k: int)) { print format(\"{0}\", y); } } }
machine Main { start state S { entry { new A((n = 1, k = 2)); } } }
module M = replace A with B in { Main, A };
",
        "machine A(x: (n: int, k: int)) { start state S { entry { assert x.n > 0; } } }
machine B(x: (n: int, k: int)) { start state S { entry { print f\"{x}\"; } } }
machine Main { start state S { entry { new A((n = 1, k = 2)); } } }
module M = replace A with B in { Main, A };
",
    );
}

#[test]
fn what_needs_a_person() {
    let note = |name: &str| format!("{name}: the start state of a machine takes no payload in P 4");
    // The name of each is taken in the other.
    let source = "machine A { var y: int; start state S { entry (x: int) { y = x + 1; } } }
machine B { var x: int; start state S { entry (y: int) { x = y + 1; } } }
machine Main { start state S { entry { new A(1); } } }
module M = replace A with B in { Main, A };
";
    let (text, notes) = migrated(source);
    assert_eq!(text, source);
    assert_eq!(notes, [note("A"), note("B")]);
    // The payload of such a machine is one value, too.
    let (text, _) = migrated(
        "interface I((int, int));
machine A { start state S { entry (x: (int, int)) { } } }
machine Main { start state S { entry { new I(1, 2); } } fun more() { new A(1, 2); } }
module M = { Main, A, A -> I };
",
    );
    assert!(
        text.contains("new I((1, 2)); } } fun more() { new A((1, 2)); }"),
        "{text}"
    );

    let source = "event e;
interface I((n: int, k: int)) receives e;
machine A { start state S { entry (x: (n: int, k: int)) { } ignore e; } }
machine Main { start state S { entry { new I((n = 1, k = 2)); } } }
module M = { Main, A -> I };
";
    let (text, notes) = migrated(source);
    assert_eq!(text, source);
    assert!(notes.contains(&note("A")), "{notes:?}");
}

#[test]
fn what_stands_around_stays() {
    check(
        "event e;
machine Node // a node
    receives e;
{
    // who to tell
    var peer: machine;
    start state S {
        entry /* one */ (x: (p: machine, // the other one
            n: int)) /* two */
        {
            peer = x.p; // keep it
            assert x.n > 0;
        }
        ignore e;
    }
}",
        "event e;
machine Node(peer: machine, n: int) // a node
    receives e;
{
    // who to tell
    start state S {
        entry /* one */ // the other one
 /* two */
        {
            // keep it
            assert n > 0;
        }
        ignore e;
    }
}",
    );
}

#[test]
fn handlers_directly_in_a_machine() {
    check(
        "event e;
machine Node { entry (x: int) { assert x > 0; } on e do { } }",
        "event e;
machine Node(x: int) { entry { assert x > 0; } on e do { } }",
    );
}

#[test]
fn other_payloads_stay() {
    for same in [
        "machine Node { start state S { entry { goto T, 1; } } state T { entry (x: int) { } } }",
        "machine Node(x: int) { start state S { entry { assert x > 0; } } }",
        "event e: int; machine Node { start state S { on e do (x: int) { } } }",
        "machine Node { start state S { entry Begin; } fun Begin() { } }",
    ] {
        check(same, same);
    }
}

#[test]
fn a_changed_payload_keeps_a_variable_with_the_new_type() {
    check(
        "machine Node { start state S { entry (x: seq[(int)]) { x = []; } } }",
        "machine Node(start_x: seq[int]) { start state S { entry { var x: seq[int] = start_x; x = []; } } }",
    );
}

#[test]
fn an_argument_can_be_the_variable_of_a_loop() {
    let node = |params: &str, entry: &str| {
        format!("machine Node{params} {{ start state S {{ entry {entry}{{ }} }} }}\n")
    };
    let main = |code: &str| {
        format!(
            "machine Main {{ var all: seq[(a: int, b: int)]; start state S {{ entry {{ {code} }} }} }}"
        )
    };
    let old = node("", "(x: (a: int, b: int)) ");
    let new = node("(a: int, b: int)", "");
    for (code, new_code) in [
        (
            "var c: (a: int, b: int); foreach (c in all) { new Node(c); }",
            "for (c in all) { new Node(a = c.a, b = c.b); }",
        ),
        (
            "var c: (a: int, b: int); foreach (c in all) { new Node(c); } c = all[0];",
            "var c: (a: int, b: int); for (c_2 in all) { new Node(a = c_2.a, b = c_2.b); } c = all[0];",
        ),
    ] {
        check(
            &format!("{old}{}", main(code)),
            &format!("{new}{}", main(new_code)),
        );
    }
}

#[test]
fn a_part_of_a_tuple_can_be_the_argument() {
    check(
        "machine Node { start state S { entry (x: (int, int)) { assert x.0 < x.1; } } }
machine Main { var p: ((int, int), int); start state S { entry { new Node(p.0); } } }",
        "machine Node(x_0: int, x_1: int) { start state S { entry { assert x_0 < x_1; } } }
machine Main { var p: ((int, int), int); start state S { entry { new Node(p.0.0, p.0.1); } } }",
    );
}

#[test]
fn other_variables_can_hide_a_parameter() {
    check(
        "event e: int;
machine Node { var count: int; start state S { entry (x: (n: int)) { count = x.n; }
    on e do (count: int) { assert count > 0; } }
    fun f() { var count: int; count = 3; }
    fun g(count: int): int { return count; }
    fun h(): int { return count; }
}",
        "event e: int;
machine Node(count: int) { start state S { entry { }
    on e do (count: int) { assert count > 0; } }
    fun f() { var count: int; count = 3; }
    fun g(count: int): int { return count; }
    fun h(): int { return count; }
}",
    );
}

/// A machine, and how it looks with parameters that several machines share. The names that are
/// `taken` in one of them are taken in all.
fn shared(name: &str, is_taken: bool) -> [String; 2] {
    let (field, old, new) = match is_taken {
        true => ("var n: int; ", "n = x.n + x.k;", "n = start_n + k;"),
        false => ("", "assert x.n > x.k;", "assert start_n > k;"),
    };
    let entry = format!("entry (x: (n: int, k: int)) {{ {old} }}");
    [
        format!("machine {name} {{ {field}start state S {{ {entry} }} }}\n"),
        format!(
            "machine {name}(start_n: int, k: int) {{ {field}start state S {{ entry {{ {new} }} }} }}\n"
        ),
    ]
}

#[track_caller]
fn check_shared(machines: &[(&str, bool)], modules: &str) {
    let [old, new] = [0, 1].map(|n| {
        let machines = machines.iter();
        let machines = machines.map(|(name, is_taken)| shared(name, *is_taken)[n].clone());
        format!("{}{modules}", machines.collect::<String>())
    });
    check(&old, &new);
}

#[test]
fn all_machines_that_can_stand_for_each_other_are_one_group() {
    // `C` and `D` only have to do with each other through `A` and `B`.
    check_shared(
        &[("C", false), ("D", true), ("A", false), ("B", false)],
        "module M1 = replace A with B in { A };
module M2 = replace A with C in { A };
module M3 = replace B with D in { B };
",
    );
    // `C` stands for both of the others.
    check_shared(
        &[("A", false), ("B", true), ("C", false)],
        "module M1 = replace A with C in { A };
module M2 = replace B with C in { B };
",
    );
    // Modules inside of others.
    for module in [
        "compose { C }, (replace A with B in { A })",
        "union { C }, (replace A with B in { A })",
        "replace C with D in (replace A with B in { A, C })",
    ] {
        check_shared(
            &[("A", false), ("B", true), ("C", true), ("D", true)],
            &format!("module M = {module};\n"),
        );
    }
    let [a, b] = [("A", false), ("B", true)].map(|(name, is_taken)| shared(name, is_taken));
    let spec = "event e; spec Quiet observes e { start state S { ignore e; } }
machine Main { start state S { entry { announce e; new A((n = 1, k = 2)); } } }
";
    let new_spec = spec.replace("new A((n = 1, k = 2))", "new A(start_n = 1, k = 2)");
    check(
        &format!(
            "{}{}{spec}module M = assert Quiet in (union {{ Main }}, (replace A with B in {{ A }}));\n",
            a[0], b[0]
        ),
        &format!(
            "{}{}{new_spec}module M = union {{ Main }}, (replace A with B in {{ A }});\n",
            a[1], b[1]
        ),
    );
    // The module of a test counts, too.
    let main = "machine Main { start state S { } }\n";
    check(
        &format!(
            "{}{}{main}test t [main=Main]: {{ Main, B -> A }};\n",
            a[0], b[0]
        ),
        &format!(
            "{}{}{main}test t {{\n  system replace A with B in {{ Main, A }};\n  main Main;\n}}\n",
            a[1], b[1]
        ),
    );
}

#[test]
fn a_computed_payload_is_one_parameter_for_all_of_them() {
    let rest = "machine Main { start state S { entry { new A(make()); } } fun make(): tSetup { return (n = 1, k = 2); } }
module M = replace A with B in { Main, A };
";
    check(
        &format!(
            "type tSetup = (n: int, k: int);
machine A {{ start state S {{ entry (x: tSetup) {{ assert x.n > 0; }} }} }}
machine B {{ start state S {{ entry (y: tSetup) {{ assert y.k > 0; }} }} }}
{rest}"
        ),
        &format!(
            "type tSetup = (n: int, k: int);
machine A(x: tSetup) {{ start state S {{ entry {{ assert x.n > 0; }} }} }}
machine B(x: tSetup) {{ start state S {{ entry {{ assert x.k > 0; }} }} }}
{rest}"
        ),
    );
    // A part of what a function returns is not computed twice, either.
    check(
        "type tSetup = (n: int, k: int);
machine A { start state S { entry (x: tSetup) { assert x.n > 0; } } }
machine Main { start state S { entry { new A(make().one); new A(make().two.0); } }
    fun make(): (one: tSetup, two: (tSetup, int)) { return default((one: tSetup, two: (tSetup, int))); } }",
        "type tSetup = (n: int, k: int);
machine A(x: tSetup) { start state S { entry { assert x.n > 0; } } }
machine Main { start state S { entry { new A(make().one); new A(make().two.0); } }
    fun make(): (one: tSetup, two: (tSetup, int)) { return default((one: tSetup, two: (tSetup, int))); } }",
    );
}

#[test]
fn a_new_name_is_new_in_its_machine() {
    let model = |params: &str, entry: &str| {
        format!(
            "fun start_a() {{ }}
machine Node{params} {{ var a, a_2: int; start state S {{ {entry} }} }}
machine Other{params} {{ var a, a_2: int; start state S {{ {entry} }} }}
"
        )
    };
    check(
        &model("", "entry (x: (a: int, a_2: int)) { a = x.a + x.a_2; }"),
        &model(
            "(start_a_2: int, start_a_2_2: int)",
            "entry { a = start_a_2 + start_a_2_2; }",
        ),
    );
    // The loop variable of `foreach` needs a new name here, too.
    check(
        "machine A { var n: int; var start_n: int; var s: seq[int]; start state S { entry (x: (n: int, k: int)) {
    n = x.n + 1;
    foreach (start_n in s) { assert start_n < x.k; }
    assert start_n < n;
} } }
machine Main { start state S { entry { new A((n = 1, k = 2)); } } }",
        "machine A(start_n_2: int, k: int) { var n: int; var start_n: int; var s: seq[int]; start state S { entry {
    n = start_n_2 + 1;
    for (start_n_3 in s) { start_n = start_n_3; assert start_n < k; }
    assert start_n < n;
} } }
machine Main { start state S { entry { new A(start_n_2 = 1, k = 2); } } }",
    );
}

#[test]
fn tuples_that_stay_together() {
    // An unnamed tuple with one part is just this part in P 4.
    check(
        "machine Node { var n: int; start state S { entry (x: (int)) { n = x.0 + 1; } } }
machine Main { start state S { entry { new Node((3,)); } } }",
        "machine Node(x: int) { var n: int; start state S { entry { n = x + 1; } } }
machine Main { start state S { entry { new Node(3); } } }",
    );
    // With two parts, `x.0` stays a part.
    let main = "machine Main { start state S { entry { new Node(make()); } } fun make(): (int, int) { return (1, 2); } }";
    check(
        &format!(
            "machine Node {{ var n: int; start state S {{ entry (x: (int, int)) {{ n = x.0 + x.1; }} }} }}\n{main}"
        ),
        &format!(
            "machine Node(x: (int, int)) {{ var n: int; start state S {{ entry {{ n = x.0 + x.1; }} }} }}\n{main}"
        ),
    );
}

/// The field gets the payload when it has changed already.
#[test]
fn a_field_with_a_changed_payload_stays() {
    check(
        "machine Node { var kept: int; start state S { entry (x: int) { x = x + 1; kept = x; } } }",
        "machine Node(start_x: int) { var kept: int; start state S { entry { var x: int = start_x; x = x + 1; kept = x; } } }",
    );
}
