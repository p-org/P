//@ verify: pass
//@ check: pass
// Start values of fields, also in a spec, and variables of blocks that share a name.
enum tKind { SMALL = 4, LARGE = 2 }
type tPair = (a: int, b: bool);
event eTick: int;
machine Main {
    var count: int = 1;
    var low = -3;
    var ok: bool = true;
    var kind: tKind = SMALL;
    var pair: tPair = (a = 1, b = true);
    var plain: int;
    start state S {
        entry {
            var y = 2;
            assert count == 1 && low == -3 && ok && kind == SMALL && plain == 0;
            assert pair.a == 1 && pair.b;
            count = y;
            while (y > 0) invariant positive: y >= 0; decreasing y; {
                var z = y - 1;
                var fresh: int;
                assert fresh == 0;
                fresh = z;
                y = z;
            }
            {
                var v = count;
                assert v == 2;
            }
            {
                var v = true;
                assert v;
            }
            goto Go;
        }
    }
    state Go {
        entry {
            send this, eTick, 2;
        }
        on eTick do (n: int) {
            if (n > 0) {
                var m = n + count;
                count = m;
            } else {
                var m = ok;
                assert m;
            }
        }
    }
}
spec Seen observes eTick {
    var seen: int = 1;
    var last = LARGE;
    start state A {
        on eTick do (n: int) {
            var before = seen;
            assert before >= 1;
            if (n > 0) {
                seen = before + n;
            }
        }
    }
}
invariant at_start: forall (m: Main) :: m is S ==>
    m.count == 1 && m.low == -3 && m.ok && m.kind == SMALL && m.plain == 0
    && m.pair.a == 1 && m.pair.b;
invariant later: forall (m: Main) :: m.count >= 1 && m.ok;
invariant spec_start: Seen.seen >= 1 && Seen.last == LARGE;
test tc {
  system { Main };
  main Main;
  check Seen;
}
