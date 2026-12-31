//@ mode: compile-fail

// One malformed literal gives one error, and the code after it is still read.

event eGo;

machine Fields {
    var a: set[int] = {1, };
    var b: set[int] = {1, 2; //~ ERROR E0010: expected ',' or '}', found ';'
    var c: seq[int] = [1, ; //~ ERROR E0010: expected expression, found ';'
    var d: map[int, set[int]] = {1: {2, }; //~ ERROR E0010: expected ',' or '}', found ';'
    var e: map[int, int] = {1: }; //~ ERROR E0010: expected expression, found '}'
    var good: int = true;

    start state S {
        entry {
            good = ; //~ ERROR E0010: expected expression, found ';'
        }
    }
}

machine Statements {
    var x: set[int];

    start state S {
        entry {
            x = {1, };
            x = {1, 2; //~ ERROR E0010: expected ',' or '}', found ';'
            x = {1 2}; //~ ERROR E0010: expected ',' or '}', found integer literal
            x += ({1, ).size(); //~ ERROR E0010: expected expression, found ')'
            var y: set[int] = {1, };
            var z: set[int] = {1, 2; //~ ERROR E0010: expected ',' or '}', found ';'
            if (x == {1 2}) { //~ ERROR E0010: expected ',' or '}', found integer literal
                x = true;
            }
            for (i in [1 2]) { //~ ERROR E0010: expected ',' or ']', found integer literal
                x = true;
            }
            foo = ; //~ ERROR E0010: expected expression, found ';'
        }
        action retry when { goto S; } //~ ERROR E0010: expected a condition after `when`, found '{'
        on eGo do {
            bar = ; //~ ERROR E0010: expected expression, found ';'
        }
    }
}

test tcA {
    system { Statements, ; //~ ERROR E0010: expected identifier, found ';'
    main Statements({1, }; //~ ERROR E0010: expected ',', found ';'
    check NoSpec;
}

test tcB {
    system { Statements };
    main Statements({1, 2); //~ ERROR E0010: expected ',' or '}', found ')'
    check NoSpec({1 2}), NoSpec; //~ ERROR E0010: expected ',' or '}', found integer literal
}

machine Last {
    start state S {
        entry {
            baz = ; //~ ERROR E0010: expected expression, found ';'
        }
    }
}
