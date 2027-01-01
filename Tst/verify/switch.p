//@ verify: pass
//@ check: pass
// Each block of a 'switch' knows the value, and the last one knows what is left when there is no
// 'default'. Two enums share names of values.
enum Color { RED, GREEN, NONE }

enum Light { GREEN, YELLOW, NONE }

event eColor: Color;

machine Main {
    var light: Light = NONE;

    start state S {
        entry {
            send this, eColor, GREEN;
        }
        on eColor do (color) {
            switch (color) {
                case RED {
                    assert color != NONE;
                    light = GREEN;
                }
                case GREEN {
                    light = GREEN;
                }
                case NONE {
                    assert color == NONE;
                    light = YELLOW;
                }
            }
            assert light != NONE;
            assert color == Color.NONE ==> light == Light.YELLOW;
        }
    }
}

spec Lights observes eColor {
    var greens: int = 0;

    start state A {
        on eColor do (color) {
            switch (color) {
                case GREEN {
                    greens += 1;
                }
                case RED, NONE {}
            }
            assert color == GREEN ==> greens > 0;
        }
    }
}

invariant counted: Lights.greens >= 0;

test tc {
  system { Main };
  main Main;
  check Lights;
}
