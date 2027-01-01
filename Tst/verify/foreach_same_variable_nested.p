//@ verify: pass
//@ check: pass
// The inner loop overwrites the variable of the outer one.
event e;
machine Main {
    start state S {
        entry {
            var s: set[int];
            var x: int;
            s.add(7);
            for (x_2 in s) { x = x_2; for (x_3 in s) { x = x_3; assert x in s; } }
        }
        ignore e;
    }
}
test tc {
  system { Main };
  main Main;
}
