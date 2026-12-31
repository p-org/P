//! Common slips, most of them the way in which another language writes the same thing. Each gives
//! one error, which says what to write instead, and what it says compiles.

use p_diag::Severity;
use p_driver::{CompileOptions, MemHost, compile};

/// Where the code of a row stands.
#[derive(Clone, Copy, Debug)]
enum In {
    /// In the `entry` of the start state.
    Code,
    /// In the start state, which has nothing else.
    State,
    /// In a machine that has no states.
    Machine,
    /// Outside of everything.
    Top,
}

fn program(place: In, code: &str) -> String {
    const EVENTS: &str = "\
event eGo: int;
event eNo;
event eReq: (client: machine, id: int);
event eOne: (client: machine);
type Row = (a: int, b: bool);
machine W {
  var got: int;
  start state S { ignore eGo, eNo, eReq, eOne; }
}
";
    let handlers = "ignore eGo, eNo, eReq, eOne;";
    match place {
        In::Code => format!(
            "{EVENTS}machine Main {{
  var x: int; var ok: bool; var text: string; var part: float;
  var s: seq[int]; var t: set[int]; var m: map[int, int]; var o: option[int];
  var w: W; var row: Row;
  start state S {{ entry {{ w = new W();\n{code}\n}} {handlers} }}
  state B {{ entry (n: int) {{ }} {handlers} }}
  state C {{ {handlers} }}
  fun Add(a: int, b: int): int {{ return a + b; }}
  fun Reset() {{ x = 0; }}
}}"
        ),
        In::State => format!(
            "{EVENTS}machine Main {{
  var x: int;
  start state S {{\n{code}\n}}
  state B {{ {handlers} }}
  fun Handle() {{ }}
}}"
        ),
        In::Machine => format!("{EVENTS}machine Main {{\n{code}\n}}"),
        In::Top => format!("{EVENTS}{code}\nmachine Main {{ start state S {{ {handlers} }} }}"),
    }
}

/// The place, the slip, the hint, and what it means here.
type Row = (In, &'static str, &'static str, &'static str);

const FOR: &str = "write `for (x in s) { .. }`, or `for (i in 0 ..< n) { .. }` to count";
const SWITCH: &str = "write `switch (x) { case 1 { .. } default { .. } }`";
const SEND: &str = "write `send target, event;` or `send target, event, payload;`";
const FUNCTION: &str = "a function is written `fun f(x: int): int { .. }`";
const DECLARE: &str = "a variable is declared with `var`, and its name comes first";
const NO_EXCEPTIONS: &str = "there are no exceptions; `assert` says what must hold";
const NO_GUARDS: &str = "a handler has no condition of its own; put an `if` into its body";
const NO_LAMBDAS: &str =
    "there are no functions without a name; `[x + 1 for x in s]` builds a collection";
const NO_IMPORTS: &str = "all files of a project see each other; another project has to be in the [dependencies] of the p.toml";
const PRINT: &str = "write `print \"..\";` or `print f\"x is {x}\";`";
const TEXT: &str = "write `f\"{x}\"` to get the text of a value";
const NONE: &str = "write `none`, in a variable of a type such as `option[int]`";
const OUTSIDE: &str = "this cannot stand inside other code; is a '}' missing above?";
const HANDLER: &str = "code belongs in a handler, such as `entry { .. }`";
const COMMAS: &str = "write commas between the names: `{ A, B }`";
const PAYLOAD: &str = "the type of the payload comes after a colon: `event e: (x: int);`";
const OBSERVES: &str = "say which events it sees: `spec S observes e1, e2 { .. }`";
const RESULT: &str = "the type of the result comes after a colon: `fun f(): int`";
const RECORD: &str = "write `(client = .., id = ..)`";
const OTHERS: &str = "ignore eGo, eNo, eReq, eOne;";

use In::{Code, Machine, State, Top};

#[rustfmt::skip]
const STATEMENTS: &[Row] = &[
    (Code, "x++;", "write `x += 1;`", "x += 1;"),
    (Code, "x--;", "write `x -= 1;`", "x -= 1;"),
    (Code, "m[1]++;", "write `m[1] += 1;`", "m[1] += 1;"),
    (Code, "row.a++;", "write `row.a += 1;`", "row.a += 1;"),
    (Code, "++x;", "write `x += 1;`", "x += 1;"),
    (Code, "--x;", "write `x -= 1;`", "x -= 1;"),
    (Code, "x =+ 1;", "write `x += 1;`", "x += 1;"),
    (Code, "x := 5;", "write `x = ..;`", "x = 5;"),
    (Code, "x == 5;", "write `x = ..;` to assign", "x = 5;"),
    (Code, "x, ok = 1, true;", "assign to one variable at a time", "x = 1; ok = true;"),
    (Code, "Reset;", "write `Reset();` to call a function", "Reset();"),
    (Code, "int y = 5;", "write `var y: int = ..;`", "var y: int = 5;"),
    (Code, "string y;", "write `var y: string;`", "var y: string;"),
    (Code, "seq[int] y;", DECLARE, "var y: seq[int];"),
    (Code, "W y;", "write `var y: W;`", "var y: W;"),
    (Code, "W y = w;", "write `var y: W;`", "var y: W; y = w;"),
    (Code, "y: int = 5;", "write `var y: ..;` to declare it", "var y: int = 5;"),
    (Code, "let y = 5;", "write `var y = ..;`", "var y = 5;"),
    (Code, "const y = 5;", "write `var y = ..;`", "var y = 5;"),
    (Code, "var y = 5, z = 6;", "declare each variable on its own", "var y = 5; var z = 6;"),
    (Code, "if x > 0 { x = 1; }", "write `if (..) { .. }`", "if (x > 0) { x = 1; }"),
    (Code, "while x > 0 { x = 0; }", "write `while (..) { .. }`", "while (x > 0) { x = 0; }"),
    (Code, "if (ok) { x = 1; } elif (x > 0) { x = 2; } else { x = 3; }", "write `else if (..) { .. }`", "if (ok) { x = 1; } else if (x > 0) { x = 2; } else { x = 3; }"),
    (Code, "if (ok) { x = 1; }\nelsif (x > 0)\n{ x = 2; }", "write `else if (..) { .. }`", "if (ok) { x = 1; } else if (x > 0) { x = 2; }"),
    (Code, "for (var i = 0; i < 3; i++) { x += i; }", FOR, "for (i in 0 ..< 3) { x += i; }"),
    (Code, "for (int i = 0; i < 3; i++) x += i;", FOR, "for (i in 0 ..< 3) x += i;"),
    (Code, "for (i of s) { x += i; }", FOR, "for (i in s) { x += i; }"),
    (Code, "for (i : s) { x += i; }", FOR, "for (i in s) { x += i; }"),
    (Code, "for i in s { x += i; }", FOR, "for (i in s) { x += i; }"),
    (Code, "for (i in range(3)) { x += i; }", "write `0 ..< n`", "for (i in 0 ..< 3) { x += i; }"),
    (Code, "switch x { case 1 { } }", SWITCH, "switch (x) { case 1 { } default { } }"),
    (Code, "match x { 1 => { } }", SWITCH, "switch (x) { case 1 { } default { } }"),
    (Code, "loop { break; }", "write `while (true) { .. }`", "while (true) { break; }"),
    (Code, "do { x += 1; } while (x < 3);", "write `while (true) { .. if (done) { break; } }`", "while (true) { x += 1; if (x >= 3) { break; } }"),
    (Code, "try { x = 1; } catch { x = 2; }", NO_EXCEPTIONS, "x = 1;"),
    (Code, "throw \"no\";", NO_EXCEPTIONS, "assert false, \"no\";"),
    (Code, "pass;", "leave it out: `{ }` is an empty block", ""),
    (Code, "delete m[1];", "write `m.remove(key);` or `s.removeAt(index);`", "m.remove(1);"),
    (Code, "assert ok : \"no\";", "the message comes after a comma: `assert ok, \"text\";`", "assert ok, \"no\";"),
    (Code, "assert ok f\"{x}\";", "the message comes after a comma: `assert ok, \"text\";`", "assert ok, f\"{x}\";"),
    (Code, "this.x = 5;", "write `x`, without `this`", "x = 5;"),
    (Code, "x = 1;\non eGo do { }", OUTSIDE, "x = 1;"),
    (Code, "x = 1;\nstate T { }", OUTSIDE, "x = 1;"),
    (Code, "return x;", "a function with a result has its type: `fun f(): int`", "return;"),
];

#[rustfmt::skip]
const SENDING: &[Row] = &[
    (Code, "send(w, eGo, 1);", "write `send w, eGo, 1;`", "send w, eGo, 1;"),
    (Code, "send eNo to w;", "write `send w, eNo;`", "send w, eNo;"),
    (Code, "send w eNo;", SEND, "send w, eNo;"),
    (Code, "send eNo, w;", "`send` has the target first: `send target, event;`", "send w, eNo;"),
    (Code, "send w, eGo 1;", SEND, "send w, eGo, 1;"),
    (Code, "send w, eGo(1);", "write `send target, eGo, ..;` or `raise eGo, ..;`", "send w, eGo, 1;"),
    (Code, "send w, eNo();", "write `send target, eNo;` or `raise eNo;`", "send w, eNo;"),
    (Code, "raise eGo(1);", "write `send target, eGo, ..;` or `raise eGo, ..;`", "raise eGo, 1;"),
    (Code, "w ! eNo;", "write `send w, eNo;`", "send w, eNo;"),
    (Code, "w.eNo();", "write `send target, eNo;`, with the payload after another comma", "send w, eNo;"),
    (Code, "w.Reset();", "a machine cannot call a function of another one; send it an event", "send w, eNo;"),
    (Code, "x = w.got;", "a machine cannot read a variable of another one; ask for the value with an event", "send w, eNo;"),
    (Code, "x = this.x;", "write `x`, without `this`", "x = x;"),
    (Code, "w = new W;", "write `new W()`", "w = new W();"),
    (Code, "new W;", "write `new W()`", "new W();"),
    (Code, "w = W();", "write `new W(..)`", "w = new W();"),
    (Code, "goto B(1);", "write `goto S;` or `goto S, payload;`", "goto B, 1;"),
    (Code, "goto B with 1;", "write `goto S;` or `goto S, payload;`", "goto B, 1;"),
    (Code, "goto state C;", "write `goto C;`", "goto C;"),
    (Code, "become C;", "write `goto C;`", "goto C;"),
    (Code, "send w, eReq, this, 3;", RECORD, "send w, eReq, (client = this, id = 3);"),
    (Code, "send w, eReq, (this, 3);", RECORD, "send w, eReq, (client = this, id = 3);"),
    (Code, "send w, eReq, (id = 3, client = this);", RECORD, "send w, eReq, (client = this, id = 3);"),
    (Code, "send w, eReq;", RECORD, "send w, eReq, (client = this, id = 3);"),
    (Code, "send w, eOne, this;", "write `(client = ..)`", "send w, eOne, (client = this);"),
];

#[rustfmt::skip]
const VALUES: &[Row] = &[
    (Code, "ok = ok and x > 1;", "write `&&`", "ok = ok && x > 1;"),
    (Code, "ok = ok or x > 1;", "write `||`", "ok = ok || x > 1;"),
    (Code, "if (ok and x > 1) { }", "write `&&`", "if (ok && x > 1) { }"),
    (Code, "ok = not ok;", "write `!`", "ok = !ok;"),
    (Code, "ok = not (ok);", "write `!`", "ok = !(ok);"),
    (Code, "ok = ok & x > 1;", "write `&&`", "ok = ok && x > 1;"),
    (Code, "ok = ok | x > 1;", "write `||`", "ok = ok || x > 1;"),
    (Code, "ok = x === 3;", "write `==`", "ok = x == 3;"),
    (Code, "ok = x !== 3;", "write `!=`", "ok = x != 3;"),
    (Code, "ok = x <> 3;", "write `!=`", "ok = x != 3;"),
    (Code, "ok = x =< 3;", "write `<=`", "ok = x <= 3;"),
    (Code, "ok = x ≤ 3;", "write `<=`", "ok = x <= 3;"),
    (Code, "ok = x ≥ 3;", "write `>=`", "ok = x >= 3;"),
    (Code, "ok = x ≠ 3;", "write `!=`", "ok = x != 3;"),
    (Code, "ok = ¬ok;", "write `!`", "ok = !ok;"),
    (Code, "ok = ok ∧ ok;", "write `&&`", "ok = ok && ok;"),
    (Code, "ok = ok ∨ ok;", "write `||`", "ok = ok || ok;"),
    (Code, "ok = 1 ∈ s;", "write `in`", "ok = 1 in s;"),
    (Code, "if (x => 3) { }", "write `>=`", "if (x >= 3) { }"),
    (Code, "if (x = 3) { }", "write `==` to compare", "if (x == 3) { }"),
    (Code, "x = x ** 2;", "there is no operator for powers", "x = x * x;"),
    (Code, "s = s ++ [1];", "write `a + b`, also for lists", "s = s + [1];"),
    (Code, "x = s[x++];", "write `x += 1;` in a statement of its own", "x = s[x]; x += 1;"),
    (Code, "x = s[x--];", "write `x -= 1;` in a statement of its own", "x = s[x]; x -= 1;"),
    (Code, "x = ok ? 1 : 2;", "write `if (c) a else b` for `c ? a : b`", "x = if (ok) 1 else 2;"),
    (Code, "x = Add(ok ? 1 : 2, 3);", "write `if (c) a else b` for `c ? a : b`", "x = Add(if (ok) 1 else 2, 3);"),
    (Code, "text = 'abc';", "a string is in double quotes: `\"abc\"`", "text = \"abc\";"),
    (Code, "text = “abc”;", "a string is in double quotes: `\"abc\"`", "text = \"abc\";"),
    (Code, "text = $\"{x}\";", "write `f\"a {x}\"`", "text = f\"{x}\";"),
    (Code, "x = 1_000;", "a number has only the digits 0 to 9", "x = 1000;"),
    (Code, "x = 0xFF;", "a number has only the digits 0 to 9", "x = 255;"),
    (Code, "x = 1; # one", "a comment starts with `//`", "x = 1; // one"),
    (Code, "x\u{a0}= 1;", "write a normal space", "x = 1;"),
    (Code, "x = (int) part;", "write `x to int` to convert a number", "x = part to int;"),
    (Code, "x = int(part);", "write `x to int` to convert a number", "x = part to int;"),
    (Code, "text = string(x);", TEXT, "text = f\"{x}\";"),
    (Code, "text = str(x);", TEXT, "text = f\"{x}\";"),
    (Code, "text = x;", TEXT, "text = f\"{x}\";"),
    (Code, "text = \"x is \" + x;", TEXT, "text = f\"x is {x}\";"),
    (Code, "print x;", TEXT, "print f\"{x}\";"),
    (Code, "println(\"a\");", PRINT, "print \"a\";"),
    (Code, "part = 1;", "write `1.0` instead of `1`, and `x to float` for others", "part = 1.0;"),
    (Code, "part = x;", "write `1.0` instead of `1`, and `x to float` for others", "part = x to float;"),
    (Code, "x = part;", "write `x to int` to drop the part after the point", "x = part to int;"),
    (Code, "s = s.map(y => y + 1);", NO_LAMBDAS, "s = [y + 1 for y in s];"),
    (Code, "row = {a = 1, b = ok};", "a record is written `(x = 1, y = 2)`, and a map `{key: value}`", "row = (a = 1, b = ok);"),
    (Code, "row = (a: 1, b: ok);", "a record has '=' between name and value: `(x = 1, y = 2)`", "row = (a = 1, b = ok);"),
    (Code, "row = (1, ok);", "write `(a = .., b = ..)`", "row = (a = 1, b = ok);"),
    (Code, "x = row[0];", "its fields are `.a`, `.b`", "x = row.a;"),
    (Code, "var only: (a: int); x = only[0];", "its only field is `.a`", "var only: (a: int); x = only.a;"),
    (Code, "x = row.0;", "its fields are `.a`, `.b`", "x = row.a;"),
    (Code, "x = row.c;", "its fields are `.a`, `.b`", "x = row.a;"),
    (Code, "m = {1 => 2};", "a map is written `{key: value}`", "m = {1: 2};"),
    (Code, "m = map();", "a map is written `{key: value}`", "m = {};"),
    (Code, "s = seq(1, 2);", "a list is written `[1, 2]`", "s = [1, 2];"),
    (Code, "t = set([1, 2]);", "a set is written `{1, 2}`", "t = {1, 2};"),
    (Code, "x = len(s);", "write `s.size()`", "x = s.size();"),
    (Code, "x = s.length;", "write 'c.size()'", "x = s.size();"),
    (Code, "x = s.size;", "write 'c.size()'", "x = s.size();"),
    (Code, "ok = s.contains;", "write 'c.contains(..)'", "ok = s.contains(1);"),
    (Code, "append(s, 1);", "write `s.append(x);` for a list and `s.add(x);` for a set", "s.append(1);"),
    (Code, "ok = contains(s, 1);", "write `x in s` or `s.contains(x)`", "ok = s.contains(1);"),
    (Code, "x = random(3);", "write `choose(n)` for a number from 0 to n, and `$` for true or false", "x = choose(3);"),
    (Code, "ok = True;", "write `true`", "ok = true;"),
    (Code, "ok = FALSE;", "write `false`", "ok = false;"),
    (Code, "o = None;", NONE, "o = none;"),
    (Code, "o = nil;", NONE, "o = none;"),
    (Code, "send self, eNo;", "the machine itself is `this`", "send this, eNo;"),
    (Code, "x = o;", "`if (var x = ..) { .. }` gives the value inside an option", "if (var y = o) { x = y; }"),
];

#[rustfmt::skip]
const TYPES: &[Row] = &[
    (Code, "var y: list[int];", "write `seq[int]`", "var y: seq[int];"),
    (Code, "var y: List<int>;", "write `seq[int]`", "var y: seq[int];"),
    (Code, "var y: seq<int>;", "write `seq[int]`", "var y: seq[int];"),
    (Code, "var y: map<int, set<int>>;", "write `map[int, set[int]]`", "var y: map[int, set[int]];"),
    (Code, "var y: int[];", "write `seq[int]`", "var y: seq[int];"),
    (Code, "var y: Set[int] = {1};", "write `set[int]`", "var y: set[int] = {1};"),
    (Code, "var y: dict[int, list[int]];", "write `map[int, seq[int]]`", "var y: map[int, seq[int]];"),
    (Code, "var y: List<(a: int, b: bool)>;", "write `seq[(a: int, b: bool)]`", "var y: seq[(a: int, b: bool)];"),
    (Code, "var y: seq<int;", "write `seq[..]`", "var y: seq[int];"),
    (Code, "var y: Optional[int];", "write `option[int]`", "var y: option[int];"),
    (Code, "var y: int?;", "write `option[int]`", "var y: option[int];"),
    (Code, "var y: boolean;", "write `bool`", "var y: bool;"),
    (Code, "var y: long;", "write `int`", "var y: int;"),
    (Code, "var y: double;", "write `float`", "var y: float;"),
    (Code, "var y: str;", "write `string`", "var y: string;"),
    (Code, "var y: String;", "did you mean 'string'?", "var y: string;"),
    (Code, "var y: list;", "write `seq[int]`, for example", "var y: seq[int];"),
    (Code, "var y: Set;", "write `set[int]`, for example", "var y: set[int];"),
    (Code, "var y: Dict;", "write `map[int, string]`, for example", "var y: map[int, string];"),
    (Code, "var y: Option;", "write `option[int]`, for example", "var y: option[int];"),
    (Code, "var y: {a: int};", "a record is written `(x: int, y: int)`", "var y: (a: int);"),
    (Top, "type T = { a: int, b: int };", "a record is written `(x: int, y: int)`", "type T = (a: int, b: int);"),
    (Top, "type T (a: int);", "write `type T = (x: int, y: int);`", "type T = (a: int);"),
    (Top, "type T { a: int }", "write `type T = (x: int, y: int);`", "type T = (a: int);"),
    (Top, "type T = (a: int; b: int);", "write commas between the fields", "type T = (a: int, b: int);"),
    (Top, "struct T { a: int; b: int; }", "write `type T = (x: int, y: int);`", "type T = (a: int, b: int);"),
];

#[rustfmt::skip]
const HANDLERS: &[Row] = &[
    (State, "on eGo (n: int) { } ignore eNo, eReq, eOne;", "write `on eGo do (x: int) { .. }`", "on eGo do (n: int) { } ignore eNo, eReq, eOne;"),
    (State, "on eGo { } ignore eNo, eReq, eOne;", "write `on eGo do { .. }`", "on eGo do { } ignore eNo, eReq, eOne;"),
    (State, "on eGo, eNo => { } ignore eReq, eOne;", "write `on eGo, eNo do { .. }`", "on eGo, eNo do { } ignore eReq, eOne;"),
    (State, "on eGo: { } ignore eNo, eReq, eOne;", "write `on eGo do { .. }`", "on eGo do { } ignore eNo, eReq, eOne;"),
    (State, "on eGo Handle; ignore eNo, eReq, eOne;", "write `on eGo do Handle;`", "on eGo do Handle; ignore eNo, eReq, eOne;"),
    (State, "on eGo do n { } ignore eNo, eReq, eOne;", "write `do (n) { .. }`", "on eGo do (n) { } ignore eNo, eReq, eOne;"),
    (State, "on eNo do () { } ignore eGo, eReq, eOne;", "leave out the empty parentheses", "on eNo do { } ignore eGo, eReq, eOne;"),
    (State, "on eGo when x > 0 do { } ignore eNo, eReq, eOne;", NO_GUARDS, "on eGo do { if (x > 0) { } } ignore eNo, eReq, eOne;"),
    (State, "on eGo if (x > 0) do { } ignore eNo, eReq, eOne;", NO_GUARDS, "on eGo do { if (x > 0) { } } ignore eNo, eReq, eOne;"),
    (State, "eGo do { } ignore eNo, eReq, eOne;", "write `on eGo do { .. }`", "on eGo do { } ignore eNo, eReq, eOne;"),
    (State, "ignore *;", "write the name of each event", OTHERS),
    (State, "on * do { }", "write the name of each event", OTHERS),
    (State, "default { }", "name the other events, each with `ignore` or `defer`", OTHERS),
    (State, "on entry { } ignore eGo, eNo, eReq, eOne;", "write `entry { .. }`, without `on`", "entry { } ignore eGo, eNo, eReq, eOne;"),
    (State, "on exit do { } ignore eGo, eNo, eReq, eOne;", "write `exit { .. }`, without `on`", "exit { } ignore eGo, eNo, eReq, eOne;"),
    (State, "entry do { } ignore eGo, eNo, eReq, eOne;", "write `entry { .. }`", "entry { } ignore eGo, eNo, eReq, eOne;"),
    (State, "entry: { } ignore eGo, eNo, eReq, eOne;", "write `entry { .. }`", "entry { } ignore eGo, eNo, eReq, eOne;"),
    (State, "entry() { } ignore eGo, eNo, eReq, eOne;", "leave out the empty parentheses", "entry { } ignore eGo, eNo, eReq, eOne;"),
    (State, "onEntry { } ignore eGo, eNo, eReq, eOne;", "write `entry { .. }`", "entry { } ignore eGo, eNo, eReq, eOne;"),
    (State, "onExit { } ignore eGo, eNo, eReq, eOne;", "write `exit { .. }`", "exit { } ignore eGo, eNo, eReq, eOne;"),
    (State, "x = 1; ignore eGo, eNo, eReq, eOne;", HANDLER, "entry { x = 1; } ignore eGo, eNo, eReq, eOne;"),
    (State, "send this, eNo; ignore eGo, eNo, eReq, eOne;", HANDLER, "entry { send this, eNo; } ignore eGo, eNo, eReq, eOne;"),
    (State, "var y: int; ignore eGo, eNo, eReq, eOne;", "declare variables in the machine, before its states", OTHERS),
    (State, "fun F() { } ignore eGo, eNo, eReq, eOne;", "move the function out of the state", OTHERS),
    (State, "state T { } ignore eGo, eNo, eReq, eOne;", "a state cannot contain another one", OTHERS),
];

#[rustfmt::skip]
const MACHINES: &[Row] = &[
    (Machine, "initial state S { }", "write `start state S { .. }`", "start state S { }"),
    (Machine, "init state S { }", "write `start state S { .. }`", "start state S { }"),
    (Machine, "start S { }", "write `start state S { .. }`", "start state S { }"),
    (Machine, "state S { }", "write `start state` for the state in which it begins", "start state S { }"),
    (Machine, "start state S { } B { }", "write `state B { .. }`", "start state S { } state B { }"),
    (Machine, "start state S: { }", "leave out ':'", "start state S { }"),
    (Machine, "y: int; start state S { }", "write `var y: ..;`", "var y: int; start state S { }"),
    (Machine, "int y; start state S { }", "write `var y: int;`", "var y: int; start state S { }"),
    (Machine, "seq[int] y; start state S { }", DECLARE, "var y: seq[int]; start state S { }"),
    (Machine, "let y = 3; start state S { }", "write `var y: ..;`", "var y: int = 3; start state S { }"),
    (Machine, "private var y: int; start state S { }", "leave out `private`", "var y: int; start state S { }"),
    (Machine, "const N = 3; start state S { }", "write constants outside of machines", "start state S { }"),
    (Machine, "event eMine; start state S { }", "write this outside of machines", "start state S { }"),
    (Machine, "start state S { } function F(y: int) { }", FUNCTION, "start state S { } fun F(y: int) { }"),
    (Machine, "start state S { } int F() { return 1; }", FUNCTION, "start state S { } fun F(): int { return 1; }"),
    (Machine, "start state S { } fun F { }", "write `fun F() { .. }`", "start state S { } fun F() { }"),
    (Machine, "start state S { } fun F(int y) { }", "write `y: int`", "start state S { } fun F(y: int) { }"),
    (Machine, "start state S { } fun F() -> int { return 1; }", RESULT, "start state S { } fun F(): int { return 1; }"),
    (Machine, "start state S { } fun F() returns int { return 1; }", RESULT, "start state S { } fun F(): int { return 1; }"),
    (Machine, "start state S { } fun F(): void { }", "leave it out: a function without a result has no type", "start state S { } fun F() { }"),
    (Machine, "x = 1; start state S { }", "code belongs in a handler, such as `entry { .. }`, or in a function", "start state S { }"),
    (Machine, "start state S { } send this, eNo;", "code belongs in a handler, such as `entry { .. }`, or in a function", "start state S { }"),
];

#[rustfmt::skip]
const DECLARATIONS: &[Row] = &[
    (Top, "event eA(x: int);", PAYLOAD, "event eA: (x: int);"),
    (Top, "event eA { x: int }", PAYLOAD, "event eA: (x: int);"),
    (Top, "event eA: int, bool;", "an event has one payload: `event e: (x: int, ok: bool);`", "event eA: (x: int, ok: bool);"),
    (Top, "event eA, eB;", "declare each event on its own", "event eA; event eB;"),
    (Top, "enum E { A; B; }", COMMAS, "enum E { A, B }"),
    (Top, "enum E { A B }", COMMAS, "enum E { A, B }"),
    (Top, "enum E x { A, B }", "leave out 'x'", "enum E { A, B }"),
    (Top, "event eA: (x: int; y: int);", "write commas between the fields", "event eA: (x: int, y: int);"),
    (Top, "event eA: (x: int y: int);", "write commas between the fields", "event eA: (x: int, y: int);"),
    (Top, "fun F(x: int; y: int) { }", "write commas between the parameters", "fun F(x: int, y: int) { }"),
    (Top, "fun F(x: int y: int) { }", "write commas between the parameters", "fun F(x: int, y: int) { }"),
    (Top, "spec M observes eGo eNo { start state S { } }", "write commas between the events: `spec S observes e1, e2 { .. }`", "spec M observes eGo, eNo { start state S { } }"),
    (Top, "enum E = { A, B }", "leave out '='", "enum E { A, B }"),
    (Top, "class M { var x: int; }", "write `machine M { .. }`", "machine M { start state S { } }"),
    (Top, "actor M { on eGo do { } }", "write `machine M { .. }`", "machine M { start state S { } }"),
    (Top, "monitor M { start state S { } }", "write `spec S observes e1, e2 { .. }`", "spec M observes eGo { start state S { } }"),
    (Top, "spec M { start state S { fun F() { } } }", OBSERVES, "spec M observes eGo { start state S { } }"),
    (Top, "spec M observe eGo { start state S { } }", OBSERVES, "spec M observes eGo { start state S { } }"),
    (Top, "spec M observes: eGo { start state S { } }", "leave out ':'", "spec M observes eGo { start state S { } }"),
    (Top, "spec machine M observes eGo { start state S { } }", "write `spec S observes e1, e2 { .. }`", "spec M observes eGo { start state S { } }"),
    (Top, "import Common;", NO_IMPORTS, ""),
    (Top, "#include \"Common.p\"", NO_IMPORTS, ""),
    (Top, "static event eA;", "leave out `static`", "event eA;"),
    (Top, "def F(x: int) { }", FUNCTION, "fun F(x: int) { }"),
    (Top, "int F() { return 1; }", FUNCTION, "fun F(): int { return 1; }"),
    (Top, "let N = 3;", "write `const n = 3;`", "const N = 3;"),
    (Top, "const int N = 3;", "write `N: int`", "const N: int = 3;"),
    (Top, "var n: int;", "a variable belongs to a machine; for a fixed value, write `const n = 3;`", "const n = 3;"),
    (Top, "machine M { start state S { } } }", "there is one '}' too many above", "machine M { start state S { } }"),
    (Top, "machine M { start state S { } }\nstate T { }", "this belongs in a machine; is there a '}' too many above?", "machine M { start state S { } state T { } }"),
    (Top, "invariant a: ∀ (w: W) :: w.got == 0;", "write `forall`", "invariant a: forall (w: W) :: w.got == 0;"),
    (Top, "invariant a: ∃ (w: W) :: w.got == 0;", "write `exists`", "invariant a: exists (w: W) :: w.got == 0;"),
    (Top, "invariant a: true ⇒ true;", "write `==>`", "invariant a: true ==> true;"),
    (Top, "invariant a: true ↔ true;", "write `<==>`", "invariant a: true <==> true;"),
    (Top, "invariant forall (w: W) :: w.got == 0;", "an invariant needs a name: `invariant small: ..;`", "invariant a: forall (w: W) :: w.got == 0;"),
    (Top, "invariant a: forall (w: W): w.got == 0;", "write two colons: `forall (w: W) :: ..`", "invariant a: forall (w: W) :: w.got == 0;"),
    (Top, "invariant a: true && (forall (w: W) w.got == 0);", "write two colons: `forall (w: W) :: ..`", "invariant a: true && (forall (w: W) :: w.got == 0);"),
    (Top, "test tc: { system { Main }; main Main; }", "leave out ':'", "test tc { system { Main }; main Main; }"),
    (Top, "test tc { system = { Main }; main Main; }", "leave out '='", "test tc { system { Main }; main Main; }"),
    (Top, "test tc { system { Main }; main = Main; }", "leave out '='", "test tc { system { Main }; main Main; }"),
    (Top, "test tc { system { Main }; main new Main; }", "leave out 'new'", "test tc { system { Main }; main Main; }"),
];

/// What looks a little like one of the slips above, but is another mistake, so that the hint for the
/// slip would be wrong. Without a hint, the message has to be enough.
#[rustfmt::skip]
const NOT_THE_SLIP: &[Row] = &[
    (Code, "x = 3 - ;", "", "x = 3 - 1;"),
    (Code, "x = +1;", "", "x = 1;"),
    (Code, "x += ) 1;", "", "x += (1);"),
    (Code, "--x == 1;", "", "x -= 1;"),
    (Code, "if (x =1) { }", "write `==` to compare", "if (x == 1) { }"),
    (Code, "x = choose;", "", "x = choose(3);"),
    (Code, "text = o;", "write `f\"{x}\"` to get the text of a value", "text = f\"{o}\";"),
    (Code, "ok = o;", "", "ok = o == none;"),
    (Code, "x.push(1);", "", "s.append(1);"),
    (Code, "send w, this;", "", "send w, eNo;"),
    (Code, "send (w) eNo;", SEND, "send w, eNo;"),
    (Code, "send (row).a;", SEND, "send w, eGo, row.a;"),
    (Code, "send eNo;", SEND, "send w, eNo;"),
    (Code, "send eGo to w 5;", SEND, "send w, eGo, 5;"),
    (Code, "row = (x, ok;", "", "row = (a = x, b = ok);"),
    (Code, "m = { 1 = 2 };", "a map is written `{key: value}`", "m = { 1: 2 };"),
    (Code, "t = { x 3 };", "", "t = { x, 3 };"),
    (Code, "text = \"a\"b;", "", "text = \"a\";"),
    (Code, "x = 3 x;", "", "x = 3 * x;"),
    (Code, "print \"a\" \"b\";", "", "print \"ab\";"),
    (Code, "ok = $ 3;", "", "ok = $;"),
    (Code, "Reset() { x = 1; }", "", "Reset(); x = 1;"),
    (Code, "send w, eNo\n x = 1;", "", "send w, eNo;\n x = 1;"),
    (Code, "x x + 1;", "", "x = x + 1;"),
    (Code, "int = 5;", "", "x = 5;"),
    (Code, "this = w;", "", "w = w;"),
    (Code, "var y: Row[int];", "", "var y: Row;"),
    (State, "start { }", "a state cannot contain another one", "entry { }"),
    (State, "on ) do { }", "", "on eGo do { }"),
    (State, "entry (y: int, ) { }", "", "entry (y: int) { }"),
    (State, "on eGo goto B { }", "", "on eNo goto B;"),
    (State, "on eGo Handle { }", "", "on eGo do { }"),
    (State, "Handle;", "", "entry { Handle(); }"),
    (Machine, "start { }", "", "start state S { }"),
    (Machine, "var state: int; start state S { }", "", "var status: int; start state S { }"),
    (Machine, "var any: int; start state S { }", "", "var some: int; start state S { }"),
    (Machine, "init y: int; start state S { }", "", "var y: int; start state S { }"),
    (Machine, "y; start state S { }", "", "var y: int; start state S { }"),
    (Machine, "int; start state S { }", "", "var y: int; start state S { }"),
    (Machine, "start state S { } fun F(y: int: bool) { }", "", "start state S { } fun F(y: int) { }"),
    (Top, "enum E = 3;", "", "enum E { A }"),
    (Top, "enum E { A -> B }", "", "enum E { A, B }"),
    (Top, "enum E { A, event eB; }", "", "enum E { A } event eB;"),
    (Top, "enum E { A spec }", "", "enum E { A }"),
    (Top, "type T = (a: int];", "", "type T = (a: int);"),
    (Top, "event eA: int < 3;", "", "event eA: int;"),
    (Top, "event eA: int, eB: int;", "an event has one payload: `event e: (x: int, ok: bool);`", "event eA: int; event eB: int;"),
    (Top, "spec M observes eGo;", "", "spec M observes eGo { start state S { } }"),
    (Top, "spec : observes eGo { }", "", "spec M observes eGo { start state S { } }"),
    (Top, "invariant small forall (w: W) :: w.got < 5;", "", "invariant small: forall (w: W) :: w.got < 5;"),
    (Top, "test tc { ; system { Main }; main Main; }", "", "test tc { system { Main }; main Main; }"),
];

/// The messages and hints of the errors in a program.
fn errors(source: &str) -> Vec<(String, Option<String>)> {
    let mut host = MemHost::new();
    host.add_file("/work/Slip.p", source);
    let options = CompileOptions {
        pfiles: vec!["/work/Slip.p".to_string()],
        ..Default::default()
    };
    (compile(&host, &options).diagnostics.iter())
        .filter(|d| d.severity == Severity::Error)
        .map(|d| (d.message.clone(), d.help.clone()))
        .collect()
}

#[test]
fn a_common_slip_gives_one_error_that_says_what_to_write() {
    let mut wrong = Vec::new();
    let tables = [
        STATEMENTS,
        SENDING,
        VALUES,
        TYPES,
        HANDLERS,
        MACHINES,
        DECLARATIONS,
        NOT_THE_SLIP,
    ];
    for &(place, slip, hint, fixed) in tables.iter().copied().flatten() {
        let found = errors(&program(place, slip));
        let expected = Some(hint.to_string()).filter(|hint| !hint.is_empty());
        if found.len() != 1 || found[0].1 != expected {
            wrong.push(format!(
                "{slip}\n    expected {expected:?}\n    found {found:?}"
            ));
        }
        let left = errors(&program(place, fixed));
        if !left.is_empty() {
            wrong.push(format!("{fixed}\n    should compile: {left:?}"));
        }
    }
    assert!(
        wrong.is_empty(),
        "{} wrong:\n{}",
        wrong.len(),
        wrong.join("\n")
    );
}

/// The message for a missing `;` names the line only if the next one can start a statement.
#[test]
fn a_missing_semicolon_is_shown_where_the_statement_ends() {
    let at_line_end = "expected ';' at the end of this line";
    for (place, code, message) in [
        (Code, "x = 1\nx = 2;", at_line_end),
        (Code, "x = x\n1;", "expected ';', found integer literal"),
        (Top, "event eA\n(a: int);", "expected ';', found '('"),
        (Top, "event eA\nevent eB;", at_line_end),
    ] {
        let found = errors(&program(place, code));
        assert_eq!(found.len(), 1, "{code}: {found:?}");
        assert_eq!(found[0].0, message, "{code}");
    }
    // The end of the file is the end of a line, too.
    assert_eq!(errors("event eA")[0].0, at_line_end);
    let constant = "a constant without a value needs a type: `const n: int;`";
    assert_eq!(errors("const n")[0].0, constant);
}

/// A cast to a type with the name of a collection in another language, and what follows it.
#[test]
fn a_name_from_another_language_can_be_the_name_of_a_type() {
    for code in [
        "type List = int; fun F(x: int): bool { return x as List < 3; }",
        "type List = seq[int]; fun F(s: seq[int]): int { return s as List [0]; }",
        "type Set = (a: int); fun F(s: Set): Set { var t: Set; t = s; return t; }",
    ] {
        assert_eq!(errors(&program(Top, code)), [], "{code}");
    }
}

/// After an inner statement, the outer one goes on. So the stray `enum` below has no part in the
/// message about `x`.
#[test]
fn a_wrong_word_in_a_block_gives_no_hint_after_the_block() {
    let code = "receive { case eGo: (n: int) { enum }\n x = 1; }";
    let found = errors(&program(Code, code));
    assert_eq!(found[0].0, "expected statement, found 'enum'");
    assert_eq!(found[1].0, "expected '}', found identifier 'x'");
    assert_eq!(found[1].1, None);
}
