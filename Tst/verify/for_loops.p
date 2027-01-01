//@ verify: pass
//@ check: pass
event eTick: int;
machine Main {
    var total: int;
    var size: int = 4;
    start state S {
        entry {
            // In an invariant of a range loop, the variable is the number of the next round.
            var n = size;
            var twice = 0;
            for (i in 0 ..< n)
                invariant sum: twice == 2 * i;
            {
                assert i >= 0 && i < n;
                twice += 2;
            }
            assert twice == 8;

            var odd = 0;
            for (i in 0 ..< 10)
                invariant odd >= 0;
                invariant odd <= i;
            {
                if (i % 2 == 0) { continue; }
                odd += 1;
            }
            assert odd <= 10;

            // After a 'break' only the invariants are known.
            var found = -1;
            for (i in 2 ..< n)
                invariant found == -1 || found == 3;
            {
                if (i == 3) { found = i; break; }
            }
            assert found == -1 || found == 3;

            // A round that ends with 'break' does not count.
            var rounds = 0;
            for (i in 0 ..< n)
                invariant rounds == i;
            {
                if (i == 2) { break; }
                rounds += 1;
            }
            assert rounds >= 0 && rounds <= 4;

            // An empty range.
            for (i in n ..< 1) { assert false; }

            total = twice;
            goto Go;
        }
        ignore eTick;
    }
    state Go {
        entry { send this, eTick, total; }
        on eTick do (n: int) {
            var steps = 0;
            for (i in 0 ..< n)
                invariant steps == i;
            {
                for (j in i ..< i + 2)
                    invariant steps == i;
                { assert j >= i; }
                steps += 1;
            }
            assert n < 0 || steps == n;
        }
    }
}
invariant positive: forall (m: Main) :: m.total >= 0;
invariant fixed: forall (m: Main) :: m.size == 4;
test tc {
  system { Main };
  main Main;
}
