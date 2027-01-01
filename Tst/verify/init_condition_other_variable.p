//@ verify: pass
//@ check: skip
// A variable that no 'init-condition' mentions starts with its default.
event e;
machine Main {
    var limit: int;
    var count: int;
    start state S {
        on e do { if (count < limit) { count = count + 1; } }
    }
}
init forall (m: Main) :: m.limit == 3;
invariant bounded: forall (m: Main) :: m.count <= m.limit && m.limit == 3;
test tc {
  system { Main };
  main Main;
}
