//@ mode: check
//@ expect: bug(AssertionFailure)
//@ engines: bugfinding, pex
//@ verify-fmt: true
//@ expect-message: yes true -3 1.5 2 a"b eGo null machine(0) GREEN (1, x) (a = 1, b = GREEN) [1, 2] {1, 2} {1: one, 2: two} [] [[1], []] {braces} 12 |

// How each kind of value looks in the text.
enum Color { RED, GREEN }

event eGo;

machine Main {
    entry {
        var e: event = eGo;
        var none: machine;
        var x: any = 12;
        var empty: seq[int];
        var text = "a\"b";
        var one = (1, "x");
        var rec = (a = 1, b = Color.GREEN);
        var numbers = {2, 1, 2};
        var names = {2: "two", 1: "one"};
        var nested = [[1], []];
        assert false, f"yes {true} {-3} {1.5} {2.0} {text} {e} {none} {this} {rec.b} {one} {rec} {[1, 2]} {numbers} {names} {empty} {nested} {{braces}} {x} |";
    }
}

test tcText {
    system { Main };
    main Main;
}
