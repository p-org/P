//@ verify: fail
//@ check: fail
// The values of an earlier case do not reach the 'default', and the other ones do.
enum Color { RED, GREEN, NONE }

event eColor: Color;

machine Main {
    var seen: int = 0;

    start state S {
        entry {
            send this, eColor, GREEN;
        }
        on eColor do (color) {
            switch (color) {
                case RED {
                    seen = 1;
                }
                default {
                    assert color == NONE;
                }
            }
        }
    }
}

test tc {
  system { Main };
  main Main;
}
