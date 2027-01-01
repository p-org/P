//@ verify: fail
//@ check: fail
// No element of the enum has this number.
event e;
enum tColor { RED = 2, BLUE = 5 }
machine Main {
    start state S {
        entry { var c: tColor; c = 3 to tColor; }
        ignore e;
    }
}
test tc {
  system { Main };
  main Main;
}
