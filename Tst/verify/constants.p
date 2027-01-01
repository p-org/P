//@ verify: pass
//@ check: pass
// Constants stand for their values, also in invariants, pure functions and the cases of a 'switch'.
enum Light { GREEN, YELLOW, NONE }

const LIMIT: int = 3;
const HIGH = LIMIT * 2 + 1;
const FIRST = (light = Light.NONE, count = LIMIT - 1);

event eCount: int;

pure Allowed(n: int): bool = n >= 0 && n <= HIGH;

machine Main {
    var light: Light = NONE;
    var steps: int = 0;

    start state S {
        entry {
            light = FIRST.light;
            assert light == NONE && FIRST.count == 2 && HIGH == 7;
            send this, eCount, LIMIT;
        }
        on eCount do (n) {
            switch (n) {
                case 0, FIRST.count {
                    steps = 1;
                }
                case LIMIT {
                    steps = HIGH;
                }
                default {
                    assert n != 3 && n != 2 && n != 0;
                    steps = 2;
                }
            }
            assert steps > 0 && (n == 3 ==> steps == 7);
        }
    }
}

invariant small: forall (m: Main) :: Allowed(m.steps) && m.steps <= HIGH;

test tc {
  system { Main };
  main Main;
}
