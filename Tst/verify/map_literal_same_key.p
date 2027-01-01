//@ verify: fail
//@ check: fail
// Nothing says that 'n' is not 1.
event eTick: int;
machine Main {
    start state S {
        entry { send this, eTick, 1; }
        on eTick do (n: int) {
            var m = {1: 1, n: 2};
        }
    }
}
test tc {
  system { Main };
  main Main;
}
