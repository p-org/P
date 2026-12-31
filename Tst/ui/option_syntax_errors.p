//@ mode: compile-fail

machine M {
    var x: option[int];

    start state S {
        entry {
            if (var v: int = x) { } //~ ERROR E0010: the variable has the type of the value inside the option, so write no type here
        }
        on idle do {
            if (var = x) { } //~ ERROR E0010: expected identifier, found '='
        }
        exit {
            if (var v) { } //~ ERROR E0010: expected '=', found ')'
        }
    }
}
