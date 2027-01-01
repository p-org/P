//@ verify: unsupported
//@ check: pass
event eUnused;

machine Sum(step: int) {
    start state S {}
}

machine Main {
    start state S {
        entry {
            var i: int;
            while (i < 3) {
                new Sum(i);
                i = i + 1;
            }
        }
    }
}

invariant step_is_not_negative: forall (s: Sum) :: s.step >= 0;

test tc {
  system { Main, Sum };
  main Main;
}
