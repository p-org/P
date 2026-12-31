#![forbid(unsafe_code)]
//! Compares the search for variables without a value with an exhaustive check of random machines.
//!
//! Every condition in these machines is a free choice, so the machine can take every way through
//! its code. The compiler has to report exactly the variables that some run reads without a value.
//!
//! `P4_FUZZ_CASES` sets the number of machines, as in `structured_differential`. A build without
//! optimizations takes a quarter of them.

use std::collections::BTreeSet;
use std::sync::Arc;

use p_checker::Verdict;
use p_checker::explicit::ExplicitConfig;
use p_checker::explicit::engine::ExplicitEngine;
use p_test_harness::generator::{SplitMix64, fuzz_case_counts};
use p_test_harness::runner::compile_in_mem;
use p_vm::ForeignRegistry;
use p_vm::compile::compile_program;

const FIELDS: usize = 3;
const STATES: usize = 3;
/// Two that return a `bool`, and two that can leave the state or wait for a message.
const HELPERS: usize = 4;
/// The driver sends the first two, or only the first one. The machine raises all three.
const EVENTS: [&str; 3] = ["eA", "eB", "eC"];

/// What the code that is being written may do.
#[derive(Clone, Copy, PartialEq)]
enum May {
    /// Exit code, code of a transition, and conditions.
    OnlyReturn,
    /// Also `goto`, `raise` and `receive`.
    Leave,
}

struct Writer<'a> {
    rng: &'a mut SplitMix64,
    out: String,
    /// Variables that are visible here.
    visible: Vec<String>,
    locals: usize,
    may: May,
    /// Only helpers before this one can be called, so that no call is recursive.
    helpers: usize,
    in_loop: bool,
    returns_bool: bool,
}

impl Writer<'_> {
    fn line(&mut self, depth: usize, text: &str) {
        self.out.push_str(&"    ".repeat(depth));
        self.out.push_str(text);
        self.out.push('\n');
    }

    fn variable(&mut self) -> String {
        self.visible[self.rng.gen_range(self.visible.len())].clone()
    }

    /// Tells the spec the value of a variable.
    fn read(&mut self, depth: usize, variable: &str, value: &str) {
        let number = number_of(variable);
        let text = format!("announce eSeen, (var_number = {number}, value = {value});");
        self.line(depth, &text);
    }

    /// A call of an earlier helper. One that gives a condition a value must return one.
    fn helper(&mut self, as_condition: bool) -> Option<String> {
        let last = match self.may {
            May::Leave if !as_condition => self.helpers,
            _ => self.helpers.min(HELPERS / 2),
        };
        (last > 0).then(|| format!("helper{}()", self.rng.gen_range(last)))
    }

    fn block(&mut self, depth: usize, fuel: usize) {
        let visible = self.visible.len();
        for _ in 0..1 + self.rng.gen_range(3) {
            self.statement(depth, fuel);
        }
        self.visible.truncate(visible);
    }

    fn nested(&mut self, depth: usize, head: &str, fuel: usize) {
        self.line(depth, &format!("{head} {{"));
        self.block(depth + 1, fuel - 1);
        self.line(depth, "}");
    }

    fn statement(&mut self, depth: usize, fuel: usize) {
        let v = self.variable();
        match self.rng.gen_range(if fuel == 0 { 9 } else { 14 }) {
            0..=2 => self.line(depth, &format!("{v} = this;")),
            3 | 4 => self.read(depth, &v, &v),
            5 => {
                let name = format!("l{}", self.locals);
                self.locals += 1;
                self.line(depth, &format!("var {name}: machine;"));
                self.visible.push(name);
            }
            6 => {
                if let Some(call) = self.helper(false) {
                    self.line(depth, &format!("{call};"));
                }
            }
            7 => {
                let mut ways = vec![match self.returns_bool {
                    true => "return $;".to_string(),
                    false => "return;".to_string(),
                }];
                if self.in_loop {
                    ways.extend(["break;".to_string(), "continue;".to_string()]);
                }
                if self.may == May::Leave {
                    let event = EVENTS[self.rng.gen_range(3)];
                    let state = self.rng.gen_range(STATES);
                    ways.extend([format!("raise {event};"), format!("goto S{state};")]);
                }
                let way = &ways[self.rng.gen_range(ways.len())];
                self.line(depth, &format!("if ($) {{ {way} }}"));
            }
            8 => {
                let call = self.helper(true).unwrap_or("$".to_string());
                let condition = match self.rng.gen_range(3) {
                    0 => format!("$ && {call}"),
                    1 => format!("{call} || $"),
                    _ => format!("if ($) {call} else $"),
                };
                let w = self.variable();
                self.line(depth, &format!("if ({condition}) {{ {v} = this; }}"));
                self.read(depth, &w, &format!("if ($) this else {w}"));
            }
            9 | 10 => {
                self.nested(depth, "if ($)", fuel);
                if self.rng.gen_bool(2, 3) {
                    self.nested(depth, "else", fuel);
                }
            }
            11 | 12 => {
                let head = ["while ($)", "for (i in 0 ..< choose(2))"][self.rng.gen_range(2)];
                // The number of a loop inside another one needs another name.
                let head = head.replace("(i ", &format!("(i{depth} "));
                let outer = std::mem::replace(&mut self.in_loop, true);
                self.nested(depth, &head, fuel);
                self.in_loop = outer;
            }
            _ if self.may == May::Leave => {
                self.line(depth, "receive {");
                for event in &EVENTS[..2] {
                    self.nested(depth + 1, &format!("case {event}:"), fuel);
                }
                self.line(depth + 1, "case eStop: { goto End; }");
                self.line(depth, "}");
            }
            _ => {}
        }
    }

    fn code(&mut self, head: &str, may: May) {
        self.may = may;
        self.nested(2, head, 3);
    }
}

/// Fields are `f0` and so on, and local variables `l0` and so on.
fn number_of(variable: &str) -> usize {
    let number: usize = variable[1..].parse().unwrap();
    number + if variable.starts_with('l') { FIELDS } else { 0 }
}

/// The source of a machine, and the names of its variables.
fn random_machine(rng: &mut SplitMix64) -> (String, Vec<String>) {
    let fields: Vec<String> = (0..FIELDS).map(|i| format!("f{i}")).collect();
    let sent = 1 + rng.gen_range(2);
    let mut w = Writer {
        rng,
        out: String::new(),
        visible: fields.clone(),
        locals: 0,
        may: May::Leave,
        helpers: 0,
        in_loop: false,
        returns_bool: true,
    };
    for i in 0..HELPERS {
        w.helpers = i;
        w.returns_bool = i < HELPERS / 2;
        if w.returns_bool {
            w.may = May::OnlyReturn;
            w.line(1, &format!("fun helper{i}(): bool {{"));
            w.block(2, 2);
            w.line(2, "return $;");
            w.line(1, "}");
        } else {
            w.may = May::Leave;
            w.nested(1, &format!("fun helper{i}()"), 3);
        }
    }
    w.helpers = HELPERS;
    w.returns_bool = false;
    for s in 0..STATES {
        w.line(1, &format!("state S{s} {{"));
        if w.rng.gen_bool(2, 3) {
            w.code("entry", May::Leave);
        }
        if w.rng.gen_bool(1, 3) {
            w.code("exit", May::OnlyReturn);
        }
        for event in EVENTS {
            let target = w.rng.gen_range(STATES);
            match w.rng.gen_range(5) {
                0 => w.line(2, &format!("ignore {event};")),
                1 => w.line(2, &format!("on {event} goto S{target};")),
                2 => w.code(&format!("on {event} goto S{target} with"), May::OnlyReturn),
                _ => w.code(&format!("on {event} do"), May::Leave),
            }
        }
        w.line(2, "ignore eStop;");
        w.line(1, "}");
    }
    let names = fields.iter().cloned();
    let names: Vec<String> = names
        .chain((0..w.locals).map(|i| format!("l{i}")))
        .collect();
    let code = w.out;
    let send = [
        "send this, eA;",
        "if ($) { send this, eA; } else { send this, eB; }",
    ][sent - 1];
    let numbers: Vec<String> = (0..names.len()).map(|i| i.to_string()).collect();
    let numbers = numbers.join(", ");
    let source = format!(
        "event eA; event eB; event eC; event eStop;
event eSeen: (var_number: int, value: any);

spec HasValue(which: int) observes eSeen {{
    start state Init {{
        on eSeen do (s: (var_number: int, value: any)) {{
            assert s.var_number != which || s.value != null, \"no value\";
        }}
    }}
}}

spec IsNotRead(which: int) observes eSeen {{
    start state Init {{
        on eSeen do (s: (var_number: int, value: any)) {{
            assert s.var_number != which, \"read\";
        }}
    }}
}}

machine M(messages: int) {{
    var f0: machine; var f1: machine; var f2: machine;
    // It has all its messages before it does anything else.
    start state Start {{
        entry {{
            announce eSeen, (var_number = {}, value = 0);
            for (i in 0 ..< choose(messages)) {{ {send} }}
            for (i in 0 ..< 3) {{ send this, eStop; }}
            goto S0;
        }}
    }}
{code}
    state End {{ ignore eA, eB, eC, eStop; }}
}}

test tcShort(which: int in [{numbers}]) {{
    system {{ M }};
    main M(3);
    check HasValue(which);
}}

test tcLong(which: int in [{numbers}]) {{
    system {{ M }};
    main M(8);
    check HasValue(which);
}}

test tcRead(which: int in [{numbers}]) {{
    system {{ M }};
    main M(3);
    check IsNotRead(which);
}}
",
        names.len()
    );
    (source, names)
}

#[test]
fn the_compiler_reports_what_some_run_reads_without_a_value() {
    let (cases, _) = fuzz_case_counts();
    let cases = if cfg!(debug_assertions) {
        cases.div_ceil(4)
    } else {
        cases
    };
    let (mut reported, mut fine, mut never_run, mut cut) = (0, 0, 0, 0);
    for seed in 0..cases as u64 {
        let mut rng = SplitMix64::new(0xA551_6ED0 + seed);
        let (source, names) = random_machine(&mut rng);
        let compiled = compile_in_mem("unassigned.p", &source, false, false);
        let errors: Vec<&String> = compiled.diagnostics.iter().map(|d| &d.message).collect();
        let core = (compiled.core_ir).unwrap_or_else(|| panic!("{errors:#?}\n{source}"));
        let name = |text: &str| text.split('\'').nth(1).unwrap_or(text).to_string();
        let found: BTreeSet<String> = core.unassigned.iter().map(|d| name(&d.message)).collect();
        let code = compile_program(&core).unwrap_or_else(|e| panic!("{e:?}\n{source}"));
        assert_eq!(core.plans.len(), 3 * names.len(), "{source}");
        let check = |plan: usize| {
            let config = ExplicitConfig {
                check_liveness: false,
                shrink_bug_trace: false,
                max_states: 100_000,
                ..ExplicitConfig::default()
            };
            let registry = Arc::new(ForeignRegistry::new());
            let out = ExplicitEngine::run(&core, Arc::clone(&code), plan, registry, &config);
            let report = out.check.report;
            let message = report.bug.map(|bug| bug.message);
            (report.verdict, message.unwrap_or_default())
        };
        for (i, var) in names.iter().enumerate() {
            let is_reported = found.contains(var);
            let place = || format!("seed {seed}, '{var}': {found:?}\n{source}");
            // Some ways through the machine need many messages. It is quick to find one of them, but
            // not to try all.
            match check(i + if is_reported { names.len() } else { 0 }) {
                (Verdict::Bug, message) => {
                    assert!(message.ends_with(": no value"), "{message} {}", place());
                    assert!(is_reported, "a run reads it: {}", place());
                    reported += 1;
                }
                (Verdict::Pass, _) if !is_reported => fine += 1,
                (Verdict::Pass, _) => {
                    // The code of a state that the machine never enters is checked, too.
                    assert!(var.starts_with('l'), "no run reads it: {}", place());
                    let (verdict, _) = check(2 * names.len() + i);
                    assert_eq!(verdict, Verdict::Pass, "{}", place());
                    never_run += 1;
                }
                (Verdict::Incomplete, _) => cut += 1,
                (other, message) => panic!("{other:?} {message} {}", place()),
            }
        }
    }
    println!("{reported} without a value, {fine} fine, {never_run} never run, {cut} too large");
    let all = reported + fine + never_run + cut;
    assert!(reported * 5 > all && fine * 5 > all && cut * 10 < all);
}
