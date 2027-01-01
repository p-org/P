//@ verify: pass
//@ check: pass
// A proof says what always holds. It leaves `reachable` to `p check --invariants`.
event eGo;
machine Main {
    var x: int;
    start state S {
        entry { send this, eGo; }
        on eGo do { x = 1; }
    }
}
invariant small: forall (m: Main) :: m.x == 0 || m.x == 1;
reachable changed: exists (m: Main) :: m.x == 1;
test tc {
  system { Main };
  main Main;
}
