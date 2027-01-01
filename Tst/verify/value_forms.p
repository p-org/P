//@ verify: pass
//@ check: pass
// What a proof knows about 'if (c) a else b' and 'r with (f = x)' in a machine and in an invariant.
pure larger(a: int, b: int): int = if (a > b) a else b;
pure wider(r: tRange, by: int): tRange = r with (high = r.high + larger(by, 0));

type tRange = (low: int, high: int, steps: int);

event eMove: (by: int, grow: bool);

machine Main {
    var range: tRange = (low = 0, high = 0, steps = 0);

    start state S {
        entry {
            send this, eMove, (by = 2, grow = true);
        }
        on eMove do (m) {
            var before = range;
            var by = if (m.by > 0) m.by else -m.by;
            assert by >= 0;
            range = if (m.grow) range with (high = range.high + by, steps = range.steps + 1) else range with (low = range.low - by);
            assert range.high >= before.high && range.low <= before.low;
            assert wider(range, -1) == range && larger(by, -1) == by;
            assert range.steps == before.steps + if (m.grow) 1 else 0;
        }
    }
}

spec Moves observes eMove {
    var total: tRange = (low = 0, high = 0, steps = 0);

    start state A {
        on eMove do (m) {
            total = total with (steps = total.steps + if (m.grow) 1 else 2);
            assert total.low == 0;
        }
    }
}

invariant chosen: if (Moves.total.steps > 5) true else forall (m: Main) :: wider(m.range, 3).high > m.range.high;
invariant ordered: forall (m: Main) :: m.range.low <= m.range.high && m.range.steps >= 0;
invariant low: Moves.total.low == 0 && Moves.total == Moves.total with (low = 0);
invariant counted: if (Moves.total.steps == 0) Moves.total.high == 0 else Moves.total.steps > 0;

test tc {
  system { Main };
  main Main;
  check Moves;
}
