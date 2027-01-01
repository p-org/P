//@ verify: fail
//@ check: pass
// The proof covers every value of a parameter, a test only those it lists.
event e;
const size: int;
machine Main {
    start state S {
        entry { assert size == 3; }
        ignore e;
    }
}
test tc(size_value: int in [3]) {
  system { Main };
  main Main;
  define size = size_value;
}
