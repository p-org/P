//@ verify: fail
//@ check: fail
// A variable gets its value again each time the declaration runs.
event e;
machine Main {
    var count: int = 1;
    start state S {
        entry {
            var i = 0;
            var sum = 0;
            while (i < 2) invariant range: i >= 0 && i <= 2; decreasing 2 - i; {
                var x: int;
                x = x + 1;
                sum = x;
                i = i + 1;
            }
            assert sum == 2;
        }
        ignore e;
    }
}
test tc {
  system { Main };
  main Main;
}
