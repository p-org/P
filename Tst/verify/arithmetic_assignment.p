//@ verify: pass
//@ check: pass
event eTick: int;
machine Main {
    var count: int;
    var seen: map[int, int];
    var turn: int;
    start state S {
        entry {
            var x = 3;
            x *= x;
            x -= 2;
            x %= 4;
            assert x == 3;
            count += x;
            seen[1] = 0;
            seen[x] = 5;
            seen[x] += 1;
            seen[1] += seen[x];
            assert seen[1] == 6 && seen[3] == 6;
            turn = 1;
            seen[turn] += 10;
            Advance();
            seen[turn] -= seen[turn - 2];
            assert turn == 3 && seen[1] == 16 && seen[3] == -10;
            send this, eTick, 1;
        }
        on eTick do (n: int) {
            if (n > 0) {
                count += n;
            }
        }
    }
    fun Advance() { turn += 2; }
}
spec Total observes eTick {
    var total: int;
    start state A {
        on eTick do (n: int) {
            if (n > 0) {
                total += n;
            }
        }
    }
}
invariant positive: forall (m: Main) :: m.count >= 0;
invariant sum: Total.total >= 0;
test tc {
  system { Main };
  main Main;
  check Total;
}
