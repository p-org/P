//@ verify: pass
//@ check: pass
// An enum variable starts with the smallest value, not the first one.
event e;
enum Color { Red = 1, Blue = 0 }
machine Main {
    start state S {
        entry {
            var c: Color;
            assert c == Blue;
        }
        ignore e;
    }
}
test tc {
  system { Main };
  main Main;
}
