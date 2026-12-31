//@ verify: pass
//@ check: pass

// Fields without a value start with the default of their type, also in a machine that `new`
// creates. The default of an enum is its smallest value.

event eGo: int;

enum Color { RED = 4, GREEN = 0, BLUE = 9 }

enum Late { ONE = 5, TWO = 3 }

type tRow = (c: Color, l: Late, r: machine);

machine Node {
    var c: Color;
    var l: Late;
    var row: tRow;
    var pair: (Late, bool, int);
    var m: machine;
    var q: seq[int];

    start state S {
        entry {}
        on eGo do (n) {
            assert c == default(Color) && l == default(Late) && row == default(tRow);
            assert c == GREEN, "color";
            assert l == TWO, "late";
            assert m == null && pair == default((Late, bool, int)), "rest";
        }
    }
}

machine Main {
    entry {
        send this, eGo, 0;
    }
    on eGo do (n) {
        send new Node(), eGo, 1;
    }
}

init-condition forall (m: machine) :: m is Main;
invariant c: forall (n: Node) :: n.c == GREEN && n.l == TWO && n.row == default(tRow) && n.pair == default((Late, bool, int)) && n.m == null;
invariant c2: forall (n: Node) :: n.row.l == TWO && n.row.c == GREEN && n.pair.0 == TWO;

test tc {
    system { Main, Node };
    main Main;
}
