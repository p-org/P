//@ verify: fail
//@ check: fail
// 'with' changes only the fields that it names.
type tPair = (x: int, y: int);

event eMove: tPair;

machine Main {
    start state S {
        entry {
            send this, eMove, (x = 1, y = 1);
        }
        on eMove do (pair) {
            var next = pair with (x = 0);
            assert next.x == 0 && next.y == 0;
        }
    }
}

test tc {
  system { Main };
  main Main;
}
