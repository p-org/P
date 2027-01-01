//@ verify: fail
//@ check: pass
// Before its entry code has run, `copy` is 0 but the parameter `step` already has its value.
// (`p check` does not evaluate invariants.)
event eUnused;

machine Sum(step: int) {
    var copy: int;

    start state S {
        entry {
            copy = step;
        }
        ignore eUnused;
    }
}

machine Main {
    start state S {
        entry {
            new Sum(2);
        }
        ignore eUnused;
    }
}

invariant same: forall (s: Sum) :: s.copy == s.step;

test tc {
  system { Main, Sum };
  main Main;
}
