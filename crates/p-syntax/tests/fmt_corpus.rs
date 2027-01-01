//! Unit, edge-case, and full 500+ file corpus tests for the canonical P formatter (`p fmt`).

use std::path::{Path, PathBuf};

use p_span::{FileId, SourceMap};
use p_syntax::{FormatOptions, TriviaKind, TriviaMap, format_p, parse};

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("crates/")
        .parent()
        .expect("repo root")
        .to_path_buf()
}

fn collect_p_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut entries: Vec<_> = entries.filter_map(Result::ok).collect();
    entries.sort_by_key(|e| e.file_name());
    for entry in entries {
        let p = entry.path();
        if entry
            .file_name()
            .to_str()
            .is_some_and(|n| n.starts_with('.'))
        {
            continue;
        }
        if p.is_dir() {
            collect_p_files(&p, out);
        } else if p.extension().and_then(|e| e.to_str()) == Some("p") {
            out.push(p);
        }
    }
}

/// Strips `Span { file: FileId(...), start: ..., end: ... }` from a `Debug` AST dump
/// so two parsed `ProgramFile` trees can be compared for exact structural equivalence.
fn strip_spans(debug_str: &str) -> String {
    let mut out = String::with_capacity(debug_str.len());
    let mut rest = debug_str;
    while let Some(pos) = rest.find("Span {") {
        out.push_str(&rest[..pos]);
        out.push_str("Span");
        let after = &rest[pos + 6..];
        if let Some(close) = after.find('}') {
            rest = &after[close + 1..];
        } else {
            rest = after;
            break;
        }
    }
    out.push_str(rest);
    out
}

/// Extracts normalized ordered comments from a `TriviaMap` for exact 1:1 losslessness checks.
///
/// - `LineComment`: exact text with trailing horizontal whitespace stripped.
/// - `BlockComment`: `\r\n`/`\r` normalized to `\n`, each line trimmed so re-indentation of
///   standalone block comments never causes false negatives while every character of every
///   comment line is still verified verbatim in order.
fn extract_normalized_comments(src: &str, trivia: &TriviaMap) -> Vec<(TriviaKind, String)> {
    trivia
        .items()
        .iter()
        .map(|t| {
            let raw = &src[(t.span.start as usize)..(t.span.end as usize)];
            let norm = match t.kind {
                TriviaKind::LineComment => raw.trim_end().to_string(),
                TriviaKind::BlockComment => raw
                    .replace("\r\n", "\n")
                    .replace('\r', "\n")
                    .split('\n')
                    .map(str::trim)
                    .collect::<Vec<_>>()
                    .join("\n"),
            };
            (t.kind, norm)
        })
        .collect()
}

fn assert_format_invariants(label: &str, src: &str, opts: &FormatOptions) -> String {
    let orig = parse(FileId(0), src);
    assert!(
        orig.errors.is_empty(),
        "{label}: expected valid input P source, got errors: {:?}",
        orig.errors
    );

    let fmt1 = format_p(src, opts).unwrap_or_else(|e| {
        panic!("{label}: format_p failed on valid source: {e:?}");
    });

    // No CRLF, no trailing whitespace on any line, single trailing newline if non-empty.
    assert!(
        !fmt1.contains('\r'),
        "{label}: formatted output contains CR"
    );
    for (idx, line) in fmt1.lines().enumerate() {
        assert!(
            !line.ends_with(' ') && !line.ends_with('\t'),
            "{label}: trailing whitespace on line {}: {:?}",
            idx + 1,
            line
        );
    }
    if !fmt1.is_empty() {
        assert!(
            fmt1.ends_with('\n') && !fmt1.ends_with("\n\n"),
            "{label}: expected single trailing newline"
        );
    }

    // Reparse formatted output with zero errors.
    let reparsed = parse(FileId(0), &fmt1);
    assert!(
        reparsed.errors.is_empty(),
        "{label}: formatted output failed to parse:\n--- FORMATTED ---\n{fmt1}\n--- ERRORS ---\n{:?}",
        reparsed.errors
    );

    // Exact 1:1 ordered comment preservation.
    let orig_comments = extract_normalized_comments(src, &orig.trivia);
    let fmt1_comments = extract_normalized_comments(&fmt1, &reparsed.trivia);
    assert_eq!(
        orig_comments, fmt1_comments,
        "{label}: comment mismatch!\n--- FORMATTED ---\n{fmt1}"
    );

    // Exact span-agnostic AST structural equivalence.
    let orig_ast = strip_spans(&format!("{:?}", orig.file));
    let fmt1_ast = strip_spans(&format!("{:?}", reparsed.file));
    assert_eq!(
        orig_ast, fmt1_ast,
        "{label}: AST changed after formatting!\n--- FORMATTED ---\n{fmt1}"
    );

    // Strict idempotency.
    let fmt2 = format_p(&fmt1, opts).unwrap_or_else(|e| {
        panic!("{label}: second format_p pass failed: {e:?}");
    });
    assert_eq!(
        fmt1, fmt2,
        "{label}: formatter is NOT idempotent!\n--- PASS 1 ---\n{fmt1}\n--- PASS 2 ---\n{fmt2}"
    );

    fmt1
}

#[test]
fn formats_messy_code_to_canonical_4_space_output() {
    let src = "event   ePing:int;\n\n\n\nmachine   M{\nvar   x,y:int;\nstart state  S{\nentry{\nx=1+2*3;\nif(x>5){send this,ePing,x;}else if(x==5){x=0;}else{return;}\n}\non ePing do(v:int){x=v;}\n}\n}\n";
    let formatted = assert_format_invariants("messy", src, &FormatOptions::default());
    let expected = "\
event ePing: int;

machine M {
    var x, y: int;

    start state S {
        entry {
            x = 1 + 2 * 3;
            if (x > 5) {
                send this, ePing, x;
            } else if (x == 5) {
                x = 0;
            } else {
                return;
            }
        }
        on ePing do (v: int) {
            x = v;
        }
    }
}
";
    assert_eq!(formatted, expected);
}

#[test]
fn handles_empty_whitespace_and_comment_only_files() {
    assert_eq!(format_p("", &FormatOptions::default()).unwrap(), "");
    assert_eq!(
        format_p("   \n\t\r\n  ", &FormatOptions::default()).unwrap(),
        ""
    );

    let comment_only = "  // file header  \n\n\n  /* block\n   * comment\n   */  \n";
    let formatted =
        assert_format_invariants("comment_only", comment_only, &FormatOptions::default());
    assert_eq!(formatted, "// file header\n\n/* block\n * comment\n */\n");
}

#[test]
fn preserves_all_comment_positions_losslessly() {
    let src = r#"// Top file banner

/* Multi-line
 * block doc comment
 */
event ePing: int; // inline ping

machine M { // machine header comment
    // var comment
    var x: int; // x counter

    /* state doc */
    start state S {
        entry {
            // before stmt
            x = 1 + /* mid expr */ 2; // after stmt
            /* trailing block inside entry */
        }
        // dangling comment inside state
    }
    // dangling comment inside machine
}
// EOF trailing comment
"#;
    let formatted = assert_format_invariants("comments", src, &FormatOptions::default());
    assert!(formatted.contains("// Top file banner"));
    assert!(formatted.contains("event ePing: int; // inline ping"));
    assert!(formatted.contains("machine M { // machine header comment"));
    assert!(formatted.contains("x = 1 + /* mid expr */ 2; // after stmt"));
    assert!(formatted.contains("// EOF trailing comment"));
}

#[test]
fn preserves_single_element_tuples_and_operator_precedence() {
    let src = r#"
type tSingle = (int);
type tSingleNamed = (a: int);
type tPair = (x: int, y: bool);

machine TuplesAndPrec {
    var t1: (int);
    var nt1: (a: int);
    var b: bool;
    var n: int;

    start state S {
        entry {
            t1 = (42,);
            nt1 = (a = 42,);
            n = (1 + 2) * 3;
            n = 1 + (2 * 3);
            n = -(-n);
            b = !(true && false);
            b = (true ==> false) ==> true;
            b = true ==> (false ==> true);
            b = (forall (x: int) :: x > 0) && true;
            b = true && forall (x: int) :: x > 0;
        }
    }
}
"#;
    let formatted = assert_format_invariants("tuples_and_prec", src, &FormatOptions::default());
    assert!(formatted.contains("type tSingle = (int);"));
    assert!(formatted.contains("type tSingleNamed = (a: int);"));
    assert!(formatted.contains("t1 = (42,);"));
    assert!(formatted.contains("nt1 = (a = 42);"));
    assert!(formatted.contains("n = (1 + 2) * 3;"));
    assert!(formatted.contains("n = 1 + 2 * 3;"));
    assert!(formatted.contains("n = -(-n);"));
    assert!(formatted.contains("b = !(true && false);"));
    assert!(formatted.contains("b = true ==> false ==> true;"));
    assert!(formatted.contains("b = true ==> (false ==> true);"));
    assert!(formatted.contains("b = (forall (x: int) :: x > 0) && true;"));
    assert!(formatted.contains("b = true && forall (x: int) :: x > 0;"));
}

/// The new names of specifications stay as they are written, and so do the old ones.
#[test]
fn formats_the_words_of_a_specification() {
    let formatted = "init forall (n: Node) :: n.count == 0;

lemma messages {
    invariant from_node: forall (e: ePing) :: sent e ==> !(e /* one */ sentBy /* who */ owner(e));
    invariant not_done: forall (n: Node) :: !(n is Done) && !(n is Init || n is Done);
    invariant order: forall (a: ePing, b: ePing) :: a before /* why */ b || !(a before b);
    invariant target: forall (e: ePing, n: Node) :: !(e targets n) || !sent e;
}

theorem /* named */ main_one {
    invariant fine: true;
}

proof {
    prove messages;
}

Theorem old {
    invariant old_one: true;
}

Proof {
    prove old;
}
";
    let messy = formatted
        .replace("    ", " ")
        .replace(" ==> ", "==>")
        .replace("proof {", "proof{")
        .replace("Proof {", "Proof{");
    for src in [formatted, &messy] {
        let out = assert_format_invariants("words", src, &FormatOptions::default());
        assert_eq!(out, formatted);
    }
}

#[test]
fn formats_plean_verification_and_ghost_constructs() {
    let src = r#"
ghost event eGhost: option[int];
axiom quorum_nonempty: forall (x: int) :: x > 0 ==> x >= 1;
axiom trivial: true;
init forall (n: Node) :: n is Idle;
init true;
pure inc(x: int): int = x + 1;
pure uninterpreted(x: int): bool;

fun contractFn(x: int)
    return (r: int);
    requires x >= 0;
    ensures r > x;

machine Node {
    ghost var log: seq[int];
    var peers: set[Node];

    start state Idle {
        entry {
            var i: int;
            while (i < 5)
                invariant bound: i <= 5;
                done_with i >= 5;
                decreasing 5 - i;
            {
                ghost send this, eGhost, default(option[int]);
                ghost announce eGhost, default(option[int]);
                i = i + 1;
            }
            for (p in peers)
                invariant ok: forall new (e: event) :: inflight e;
            {
                receive {
                    case eGhost (v: option[int]) {
                        print f"val={v}";
                    }
                }
            }
        }
    }
}

lemma helper {
    invariant causal: forall (p: eGhost, q: eGhost) :: received(q) ==> p before q && !(q before p);
    invariant waits: forall (p: eGhost) :: unsent p ==> !unsent(p) || sent p;
}

theorem safety {
    invariant s1: forall new (a: Node, b: Node) :: a == b || a != b;
}

proof MainProof {
    prove * using helper except s1;
    prove default using *;
}
"#;
    let formatted = assert_format_invariants("plean", src, &FormatOptions::default());
    assert!(formatted.contains("ghost event eGhost: option[int];"));
    assert!(formatted.contains("axiom quorum_nonempty:"));
    assert!(formatted.contains("axiom trivial: true;"));
    assert!(formatted.contains("init forall (n: Node) :: n is Idle;"));
    assert!(formatted.contains("init true;"));
    assert!(formatted.contains("done_with i >= 5;"));
    assert!(formatted.contains("decreasing 5 - i;"));
    assert!(formatted.contains("p before q && !(q before p)"));
    assert!(formatted.contains("unsent p ==> !unsent p || sent p;"));
}

#[test]
fn formats_handlers_directly_in_a_machine() {
    let src = r#"event eA; event eB;
machine M { var x: int; entry { x = 1; }
on eA do { x = 2; }  // first
defer eB; fun F() { x = 3; }

ignore eB;


exit { x = 4; } }
"#;
    let expected = r#"event eA;
event eB;

machine M {
    var x: int;

    entry {
        x = 1;
    }
    on eA do {
        x = 2;
    } // first
    defer eB;

    fun F() {
        x = 3;
    }

    ignore eB;

    exit {
        x = 4;
    }
}
"#;
    let formatted = assert_format_invariants("handlers_in_machine", src, &FormatOptions::default());
    assert_eq!(formatted, expected);
}

#[test]
fn formats_machine_parameters_and_named_arguments() {
    let src = r#"
machine  One( n:int )[buffer=queue]{ start state S{} }
machine Node(id :int,
    peers: set[ machine ], // who else
    parent: machine) receives eA; { start state S { entry { var x: machine; x=new One(n=1);
new Node( id=1,peers = p,parent=this ); new One(2); x = new  Node(1,p,this); } } }
"#;
    let expected = r#"machine One(n: int) [buffer = queue] {
    start state S {}
}

machine Node(id: int, peers: set[machine], // who else
    parent: machine) receives eA; {
    start state S {
        entry {
            var x: machine;
            x = new One(n = 1);
            new Node(id = 1, peers = p, parent = this);
            new One(2);
            x = new Node(1, p, this);
        }
    }
}
"#;
    let formatted = assert_format_invariants("machine_parameters", src, &FormatOptions::default());
    assert_eq!(formatted, expected);
}

#[test]
fn formats_test_blocks() {
    let src = r#"
spec  AtMost( most:int , names:seq[ string ] ) observes eA { ignore eA; }
test tcPlain{system{ A,B -> IB };main  Driver ;}
test tcAll( n :int in [ 1,-2 ],b: bool in[true , false] )where n>1&&( b==true ) cover  2 { // all of them
check AtMost( most=n+1,names=Names( ) ) , Quiet;
   // the machines
  system union M , { Driver };

    main Driver( n,b ); // starts
check Quiet; }
"#;
    let expected = r#"spec AtMost(most: int, names: seq[string]) observes eA {
    ignore eA;
}

test tcPlain {
    system { A, B -> IB };
    main Driver;
}

test tcAll(n: int in [1, -2], b: bool in [true, false]) where n > 1 && b == true cover 2 { // all of them
    check AtMost(most = n + 1, names = Names()), Quiet;
    // the machines
    system union M, { Driver };

    main Driver(n, b); // starts
    check Quiet;
}
"#;
    let formatted = assert_format_invariants("test_blocks", src, &FormatOptions::default());
    assert_eq!(formatted, expected);
}

#[test]
fn formats_spec_groups_replacements_and_checks_in_a_module() {
    let src = r#"
specs  Safety=A,B( y=1,x=2 ) ; // the group
module M=replace  A   with B in{ A,C };
module N = union (replace A with B in M),replace A with B in union M, { D };
test tcA {system M;main D;check Safety ,A in  N;check B( 3 )in{ C } ;}
"#;
    let expected = r#"specs Safety = A, B(y = 1, x = 2); // the group
module M = replace A with B in { A, C };
module N = union (replace A with B in M), (replace A with B in union M, { D });

test tcA {
    system M;
    main D;
    check Safety, A in N;
    check B(3) in { C };
}
"#;
    let formatted = assert_format_invariants("spec_groups", src, &FormatOptions::default());
    assert_eq!(formatted, expected);
}

#[test]
fn formats_constants_switch_and_small_syntax() {
    let src = r#"
const   N:int=3 ; // three
const /* no type */ NAMES={1:"one" ,2:"two",};
enum Color{RED,GREEN,};
machine M{
var t:(type:int,on:bool,);
// a stray one
;
entry{
switch(  N+1  ){ // which
// the first
case 1 /* one */,/* or */2{t.type=1;};
case   3 { }
// all others
default{ } // nothing
// the end
};
if(1  !in s&&!(2 in s)&&!(3!in s)){};
switch(c){case Color.RED{} default{}}
};
on eA ,eB do( x ){ }
};
machine Other{
start state S{ on eC goto S with(y){ }; on eD do(z:int){ receive{ case eA(w){ } case eB(v){} ; } }; ignore eA; };
};
test tcA(n:int in[ 1,N ]){system{M};main M;};
"#;
    let expected = r#"const N: int = 3; // three
const /* no type */ NAMES = {1: "one", 2: "two"};

enum Color { RED, GREEN }

machine M {
    var t: (type: int, on: bool);

    // a stray one

    entry {
        switch (N + 1) { // which
            // the first
            case 1 /* one */, /* or */ 2 {
                t.type = 1;
            }
            case 3 {}
            // all others
            default {} // nothing
            // the end
        }
        if (1 !in s && !(2 in s) && !(3 !in s)) {}
        switch (c) {
            case Color.RED {}
            default {}
        }
    }
    on eA, eB do (x) {}
}

machine Other {
    start state S {
        on eC goto S with (y) {}
        on eD do (z: int) {
            receive {
                case eA (w) {}
                case eB (v) {}
            }
        }
        ignore eA;
    }
}

test tcA(n: int in [1, N]) {
    system { M };
    main M;
}
"#;
    let formatted = assert_format_invariants("constants_switch", src, &FormatOptions::default());
    assert_eq!(formatted, expected);
}

#[test]
fn formats_queries() {
    let src = r#"
pure all(s:set[int]):bool=forall(x in s)::x>1;
machine M{entry{
s={x for x in s};
s = { /* a */ x /* b */ + 1 /* c */ for /* d */ x /* e */ in /* f */ s /* g */ if /* h */ x>1 /* i */ }; // j
q=[ x for x in q
   // only the large ones
   if x>1 ];
q=[i for i in(0)..<n+1];
ok = exists ( /* a */ x /* b */ in s, k,v in /* c */ ages /* d */ , i in 0..<3 ) /* e */ :: /* f */ x==v+i;
ok = (forall(x in s)::x>1)&&ok;
ok = !(exists(x in s)::x>1);
}}
invariant I:forall(m:M,x in m.s)::x>0;
"#;
    let expected = r#"pure all(s: set[int]): bool = forall (x in s) :: x > 1;

machine M {
    entry {
        s = {x for x in s};
        s = {/* a */ x /* b */ + 1 /* c */ for /* d */ x /* e */ in /* f */ s /* g */ if /* h */ x > 1 /* i */}; // j
        q = [x for x in q
            // only the large ones
            if x > 1];
        q = [i for i in 0 ..< n + 1];
        ok = exists (/* a */ x /* b */ in s, k, v in /* c */ ages /* d */, i in 0 ..< 3) /* e */ :: /* f */ x == v + i;
        ok = (forall (x in s) :: x > 1) && ok;
        ok = !exists (x in s) :: x > 1;
    }
}

invariant I: forall (m: M, x in m.s) :: x > 0;
"#;
    let formatted = assert_format_invariants("queries", src, &FormatOptions::default());
    assert_eq!(formatted, expected);
}

#[test]
fn formats_if_values_with_and_fstrings() {
    let src = r#"
machine M{entry{
x=if(x>1)2 else 3+4;
x=(if (x>1) 2 else 3)+4+(if(y)1 else 2);
x=-(if(y)1 else 2);
x=(if(y)r else s).x;
x=if(a)if(b)1 else 2 else if(c)3 else 4;
r=r with(x=1,y=[1,2,],);
r=(r with (x=1))with(y=z);
x=(if(y)r else s with(x=1));
r=(if(y)r else s)with(x=1);
x=-r.x; y=!(r with(x=1)).b;
print f"a {x+1} b {r . x} {{c}} \" \n é {if(x>1)"m\"{" else "one"}";
print f"{ {1,2} }{x in{1}}{ {1:f"{ x }"} }";
print f""; print f"{x}";
x=/* a */ if /* b */ ( /* c */ x>1 /* d */ ) /* e */ 1 /* f */ else /* g */ 2 /* h */;
r=r /* a */ with /* b */ ( /* c */ x /* d */ = /* e */ 1 /* f */ ) /* g */;
x=if(y) // one
1
// two
else 2; // three
r=r with( // one
x=1, // two
y=2 // three
);
if(if(y)true else false){}
assert (if(y)true else false)&&y&&if(y)true else false,f"x {x}";
}}
"#;
    let expected = r#"machine M {
    entry {
        x = if (x > 1) 2 else 3 + 4;
        x = (if (x > 1) 2 else 3) + 4 + (if (y) 1 else 2);
        x = -(if (y) 1 else 2);
        x = (if (y) r else s).x;
        x = if (a) if (b) 1 else 2 else if (c) 3 else 4;
        r = r with (x = 1, y = [1, 2]);
        r = r with (x = 1) with (y = z);
        x = if (y) r else s with (x = 1);
        r = (if (y) r else s) with (x = 1);
        x = -r.x;
        y = !r with (x = 1).b;
        print f"a {x + 1} b {r.x} {{c}} \" \n é {if (x > 1) "m\"{" else "one"}";
        print f"{ {1, 2} }{x in {1}}{ {1: f"{x}"} }";
        print f"";
        print f"{x}";
        x = /* a */ if (/* b */ /* c */ x > 1 /* d */) /* e */ 1 /* f */ else /* g */ 2 /* h */;
        r = r /* a */ /* b */ with (/* c */ x /* d */ = /* e */ 1 /* f */) /* g */;
        x = if (y) // one
            1
            // two
            else 2; // three
        r = r with ( // one
            x = 1, // two
            y = 2 // three
        );
        if (if (y) true else false) {}
        assert (if (y) true else false) && y && (if (y) true else false), f"x {x}";
    }
}
"#;
    let formatted = assert_format_invariants("value_forms", src, &FormatOptions::default());
    assert_eq!(formatted, expected);
}

#[test]
fn formats_module_algebra_strings_and_floats() {
    let src = r#"
event eA;
event eB;
interface IA() receives eA;
interface IB() receives eB;
machine MA receives eA; sends; { start state S { entry { var f: float; var s: string; f = .5; f = 1.0; s = "line1
line2 \"quoted\""; } } }
machine MB receives eB; sends eA; { start state S {} }
spec SpecA observes eA { start state S {} }
module M1 = hidee eA in { MA -> IA };
module M2 = hidei IA in rename IA to IB in M1;
module M3 = compose (union M1, { MB -> IB }), (assert SpecA in { MA });
test tc1 [main=MA]: assert SpecA in M3;
implementation impl1 [main=MA]: M3;
"#;
    let formatted =
        assert_format_invariants("modules_strings_floats", src, &FormatOptions::default());
    assert!(formatted.contains("f = 0.5;"));
    assert!(formatted.contains("f = 1.0;"));
    assert!(formatted.contains("s = \"line1\\nline2 \\\"quoted\\\"\";"));
    assert!(
        formatted
            .contains("module M3 = compose (union M1, { MB -> IB }), (assert SpecA in { MA });")
    );
}

#[test]
fn rejects_invalid_p_syntax_with_diagnostics() {
    let invalid = "machine Broken { start state S { entry { x = ; } }";
    let err = format_p(invalid, &FormatOptions::default()).unwrap_err();
    assert!(!err.is_empty(), "expected syntax diagnostics for invalid P");
}

#[test]
fn respects_custom_indent_width() {
    let src = "machine M { start state S { entry { return; } } }";
    let opts = FormatOptions {
        indent_width: 2,
        max_width: 100,
    };
    let formatted = assert_format_invariants("indent_2", src, &opts);
    assert_eq!(
        formatted,
        "machine M {\n  start state S {\n    entry {\n      return;\n    }\n  }\n}\n"
    );
}

#[test]
fn formats_adversarial_comments_and_all_edge_cases() {
    let src = r#"
type tAlias = /* rhs type */ int;
type tForeign;
event eA: /* payload */ int;
event eB;
eventset esAll = { eA, /* mid */ eB, halt };
enum Status {
    // first status
    OK = 0, // ok value
    ERR = -1
}
enum ShortEnum { A, B, C }
const N: int;
const K: int;

fun foreignFn(x: int): int creates IWorker;
fun contractWithComments(x: int) // header comment
    return (/* r comment */ r: int); // ret comment
    requires x > 0; // req comment
    ensures r >= x; // ens comment

machine Interleaved sends eB; receives eA; sends; {
    // var first
    var m: map[int, set[int]];
    var s: seq[int];
    var tup: (int, bool);

    // state before fun (interleaved order preserved!)
    start state Init {
        entry OnEntry;
        exit OnExit;
        defer eB;
        ignore eA;
        on eA do OnEA;
        on eB goto Next;
        on idle goto Next with OnTransition;
        on halt goto Next with (v: int) {
            ;
        }
    }

    // helper function after state
    fun OnEntry() {
        var x: int;
        x = 1 // line comment before plus
            + // line comment after plus
            2;
        x = 1 /* c1 */ + /* c2 */ 2;
        m[0] = default(set[int]);
        s.insert(0, x);
        m[0].add(x);
        m.remove(0);
        if (x > 0) {
            x = m.size() + m.values().size();
        }
        // comment before else
        else if (x == 0) {
            if ($ || $$)
                x = choose(10);
            else
                x = choose();
        }
        // comment before final else
        else {
            // empty-ish block with only comment
        }
        if (x > 1)
            if (x > 2)
                x = 3;
            else
                x = 4;
        else
            x = 5;
        tup = (x, true);
        x = tup.0;
        x = (x as any) to int;
        assert x >= 0, "non-negative";
        assume x < 100, "bounded";
        raise eA, x;
    }

    fun OnExit() { /* inline empty block comment */ }
    fun OnEA(v: int) {}
    fun OnTransition() {}

    state Next {
        entry {
            goto Init;
        }
    }
}

scenario Scen observes eA, eB {
    start hot state S {
        on eA goto Done;
    }
    cold state Done {}
}

test tcWise (n: int in [1,2],k: int in [3, 4]) where (n > 0) cover 2 {
  system { Interleaved }; main Interleaved; check Scen;
  define N = n; define K = k; }

test tcPair(N_value: int in [1, 2]) cover 2 {
  system { Interleaved };
  main Interleaved;
  define N = N_value;
}
"#;
    let formatted = assert_format_invariants("adversarial", src, &FormatOptions::default());
    assert!(formatted.contains("type tAlias = /* rhs type */ int;"));
    assert!(formatted.contains("event eA: /* payload */ int;"));
    assert!(formatted.contains("enum ShortEnum { A, B, C }"));
    assert!(formatted.contains("machine Interleaved sends eB; receives eA; sends; {"));
    assert!(formatted.contains("on eA do OnEA;"));
    assert!(formatted.contains("on eB goto Next;"));
    assert!(formatted.contains("on idle goto Next with OnTransition;"));
    assert!(formatted.contains(
        "test tcWise(n: int in [1, 2], k: int in [3, 4]) where n > 0 cover 2 {\n    system { Interleaved };\n"
    ));
}

#[test]
fn formats_entire_valid_p_corpus_idempotently_and_losslessly() {
    let root = repo_root();
    let mut files = Vec::new();
    collect_p_files(&root.join("Tst/RegressionTests"), &mut files);
    collect_p_files(&root.join("Tutorial"), &mut files);
    collect_p_files(&root.join("Tst/P4Tests"), &mut files);

    let opts = FormatOptions::default();
    let mut formatted_count = 0usize;
    let mut skipped_parse_err = 0usize;
    let mut failures: Vec<String> = Vec::new();

    for path in &files {
        let rel = path.strip_prefix(&root).unwrap().display().to_string();
        let bytes = std::fs::read(path).expect("read .p file");
        let src = String::from_utf8_lossy(&bytes);

        let orig = parse(FileId(0), src.as_ref());
        if !orig.errors.is_empty() {
            // Skip files that intentionally contain syntax errors (e.g. StaticError syntax tests).
            skipped_parse_err += 1;
            continue;
        }

        formatted_count += 1;

        let fmt1 = match format_p(src.as_ref(), &opts) {
            Ok(s) => s,
            Err(errs) => {
                failures.push(format!("{rel}: format_p returned Err: {errs:?}"));
                continue;
            }
        };

        // 1. Line-ending and trailing-whitespace invariants.
        if fmt1.contains('\r') {
            failures.push(format!("{rel}: output contains CR"));
            continue;
        }
        if let Some((idx, line)) = fmt1
            .lines()
            .enumerate()
            .find(|(_, l)| l.ends_with(' ') || l.ends_with('\t'))
        {
            failures.push(format!(
                "{rel}: trailing whitespace on line {}: {:?}",
                idx + 1,
                line
            ));
            continue;
        }

        // 2. Strict syntax validity of formatted output.
        let reparsed = parse(FileId(0), &fmt1);
        if !reparsed.errors.is_empty() {
            let mut sm = SourceMap::new();
            sm.add_file(&rel, &fmt1);
            let rendered: Vec<String> = reparsed
                .errors
                .iter()
                .map(|d| d.render_short(&sm))
                .collect();
            failures.push(format!(
                "{rel}: formatted output failed to parse:\n  {}",
                rendered.join("\n  ")
            ));
            continue;
        }

        // 3. Strict idempotency.
        let fmt2 = match format_p(&fmt1, &opts) {
            Ok(s) => s,
            Err(errs) => {
                failures.push(format!("{rel}: pass 2 format_p returned Err: {errs:?}"));
                continue;
            }
        };
        if fmt1 != fmt2 {
            let diff_line = fmt1
                .lines()
                .zip(fmt2.lines())
                .enumerate()
                .find(|(_, (a, b))| a != b)
                .map(|(i, (a, b))| format!("line {}: {a:?} != {b:?}", i + 1))
                .unwrap_or_else(|| {
                    format!(
                        "line count {} != {}",
                        fmt1.lines().count(),
                        fmt2.lines().count()
                    )
                });
            failures.push(format!("{rel}: NOT idempotent ({diff_line})"));
            continue;
        }

        // 4. Lossless 1:1 comment preservation.
        let orig_comments = extract_normalized_comments(src.as_ref(), &orig.trivia);
        let fmt1_comments = extract_normalized_comments(&fmt1, &reparsed.trivia);
        if orig_comments != fmt1_comments {
            failures.push(format!(
                "{rel}: comments mismatch (orig={}, fmt1={})",
                orig_comments.len(),
                fmt1_comments.len()
            ));
            continue;
        }

        // 5. Span-agnostic AST structural equivalence.
        let orig_ast = strip_spans(&format!("{:?}", orig.file));
        let fmt1_ast = strip_spans(&format!("{:?}", reparsed.file));
        if orig_ast != fmt1_ast {
            failures.push(format!("{rel}: AST structural mismatch after formatting"));
            continue;
        }
    }

    eprintln!(
        "p fmt corpus gate: formatted={formatted_count}, skipped_invalid_syntax={skipped_parse_err}, total={}",
        files.len()
    );

    assert!(
        formatted_count >= 500,
        "expected >= 500 valid .p files formatted, got {formatted_count} (skipped {skipped_parse_err} of {})",
        files.len()
    );
    assert!(
        failures.is_empty(),
        "p fmt corpus failures ({} of {formatted_count} files):\n{}",
        failures.len(),
        failures.join("\n")
    );
}

#[test]
fn collections_and_methods_keep_their_comments() {
    let src = r#"fun F(s: set[int]) {
  var a : seq[int] = [ /* a */ 1 , // b
    2 /* c */ , ];
  var m = { 1 /* d */ : /* e */ { } , // f
    2 : { 3 , 4 }
    // g
  };
  var none : set[int] = { /* h */ };
  s /* i */ . /* j */ add /* k */ ( a . first ( ) /* l */ ) ;
  if ( 1 in { 1 , 2 } ) { a = [ -1 , [ 5 ] [ 0 ] ] ; }
}
"#;
    let want = r#"fun F(s: set[int]) {
    var a: seq[int] = [/* a */ 1, // b
        2 /* c */];
    var m = {1 /* d */: /* e */ {}, // f
        2: {3, 4}
        // g
    };
    var none: set[int] = {/* h */};
    s /* i */ /* j */.add /* k */(a.first() /* l */);
    if (1 in {1, 2}) {
        a = [-1, [5][0]];
    }
}
"#;
    let formatted = assert_format_invariants("collections", src, &FormatOptions::default());
    assert_eq!(formatted, want);
}

#[test]
fn formats_definitions_and_constants_without_a_value() {
    let src = r#"const/*a*/limit/*b*/:/*c*/int/*d*/;// e
const    one:int=/*x*/3;
pure weight(n:int):int; pure name():string;
machine M { start state Init { entry {
// before
define/*1*/weight/*2*/(/*3*/n/*4*/:/*5*/int/*6*/,/*7*/)/*8*/=/*9*/n+1/*10*/;/*11*/ // twelve
if ($) define limit=4; else { define name( )="a"; } } } }
test tcOne {
  // first
  system {M}; main M;
  define  /*q*/ limit /*r*/ = /*s*/ 3 /*t*/ ; // u
  // last
}
test tcTwo { define weight (n)=n; system{M}; define limit=3; main M; define name()="b";}
"#;
    let want = r#"const /*a*/ limit /*b*/: /*c*/ int /*d*/; // e
const one: int = /*x*/ 3;
pure weight(n: int): int;
pure name(): string;

machine M {
    start state Init {
        entry {
            // before
            define /*1*/ weight /*2*/(/*3*/ n /*4*/: /*5*/ int /*6*/ /*7*/) /*8*/ = /*9*/ n + 1 /*10*/; /*11*/ // twelve
            if ($)
                define limit = 4;
            else {
                define name() = "a";
            }
        }
    }
}

test tcOne {
    // first
    system { M };
    main M;
    define /*q*/ limit /*r*/ = /*s*/ 3 /*t*/; // u
    // last
}

test tcTwo {
    define weight(n) = n;
    system { M };
    define limit = 3;
    main M;
    define name() = "b";
}
"#;
    let formatted = assert_format_invariants("definitions", src, &FormatOptions::default());
    assert_eq!(formatted, want);
}

#[test]
fn a_comment_stays_after_the_code_that_it_follows() {
    let src = r#"machine Worker { start state Init { on eGo do { assert true; // why
} } } // end
machine Other { // other
start state Init { // init
entry { var x = 1; x = 2; // two
if (x == 1) { x = 3; // three
} else { x = 4; } // four
} } }
test tc { system { Worker, Other }; main Other; // main
}
"#;
    let want = r#"machine Worker {
    start state Init {
        on eGo do {
            assert true; // why
        }
    }
} // end

machine Other { // other
    start state Init { // init
        entry {
            var x = 1;
            x = 2; // two
            if (x == 1) {
                x = 3; // three
            } else {
                x = 4;
            } // four
        }
    }
}

test tc {
    system { Worker, Other };
    main Other; // main
}
"#;
    let formatted = assert_format_invariants("trailing", src, &FormatOptions::default());
    assert_eq!(formatted, want);
}

#[test]
fn formats_what_a_test_expects() {
    let src = "machine M { start state S { } } invariant a : true ;
test tcOne { system { M } ; main M ; // main
expect /* 1 */ violation /* 2 */ a /* 3 */ ; // expect
}
test tcTwo { system { M }; main M; reachable   one : exists (m : M) :: m is S ; // one
// two
reachable /* 4 */ two : true ; }
";
    let want = "machine M {
    start state S {}
}

invariant a: true;

test tcOne {
    system { M };
    main M; // main
    expect /* 1 */ violation /* 2 */ a /* 3 */; // expect
}

test tcTwo {
    system { M };
    main M;
    reachable one: exists (m: M) :: m is S; // one
    // two
    reachable /* 4 */ two: true;
}
";
    let formatted = assert_format_invariants("expect", src, &FormatOptions::default());
    assert_eq!(formatted, want);
}
