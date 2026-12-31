#![forbid(unsafe_code)]
//! `expect violation X;` and `reachable name: e;` in tests of a model with foreign functions. The
//! runner does not know `--invariants`, and both have to work without it.

use p_checker::Verdict;
use p_foreign_abi::{CheckConfig, ForeignCheckHarness, ForeignSdkBuilder, args};

const MODEL: &str = "
event eAdd: int;
fun Double(x: int): int;
machine Counter {
    var n: int;
    start state S {
        on eAdd do (k: int) {
            n = Double(n + k);
        }
    }
}
machine Driver(times: int) {
    start state S {
        entry {
            var c = new Counter();
            for (i in 0 ..< times) {
                send c, eAdd, 1;
            }
        }
    }
}
invariant small: forall (c: Counter) :: c.n < 5;
test tcOnce { system { Counter }; main Driver(1); expect violation small; }
test tcTwice { system { Counter }; main Driver(2); expect violation small; }
test tcReached { system { Counter }; main Driver(2); reachable six: exists (c: Counter) :: c.n == 6; }
test tcNot { system { Counter }; main Driver(1); reachable six: exists (c: Counter) :: c.n == 6; }
";

#[test]
fn the_runner_for_foreign_code_knows_what_a_test_expects() {
    let registry = ForeignSdkBuilder::new()
        .register_fn("Double", |a| {
            args::expect_arity(a, 1, "Double")?;
            Ok(args::wrap_int(args::arg_int(a, 0)? * 2))
        })
        .build();
    let harness = ForeignCheckHarness::from_inline_p("Model.p", MODEL, registry).unwrap();
    let config = CheckConfig {
        schedules: 10,
        ..CheckConfig::default()
    };
    let reports = harness.check_selected_bugfinding(None, &config).unwrap();
    let results: Vec<_> = (reports.iter())
        .map(|r| (r.test_case.as_str(), r.verdict, r.ok))
        .collect();
    assert_eq!(
        results,
        [
            ("tcOnce", Verdict::ExpectedBugNotFound, false),
            ("tcTwice", Verdict::Bug, true),
            ("tcReached", Verdict::Pass, true),
            ("tcNot", Verdict::NotReached, false),
        ]
    );
}
