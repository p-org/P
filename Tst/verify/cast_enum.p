//@ verify: pass
//@ check: pass
// Casts between an enum and its numbers.
event e;
enum tColor { RED = 2, BLUE = 5 }
machine Main {
    start state S {
        entry {
            var c: tColor;
            assert (c to int) == 2;
            c = 5 to tColor;
            assert c == BLUE && (c to int) == 5;
        }
        ignore e;
    }
}
test tc {
  system { Main };
  main Main;
}
