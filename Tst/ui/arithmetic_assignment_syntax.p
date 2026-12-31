//@ mode: compile-fail
//@ flags: --collecting

machine Main {
    var n: int;
    start state S {
        entry {
            n + 1; //~ ERROR E0010: expected '=' or an operator such as '+=' after the variable, found '+'
            n += ; //~ ERROR E0010: expected expression
            n *= 2
            n = 1; //~ ERROR E0011: expected ';'
            n %= (2; //~ ERROR E0010: expected
            n = 1;
        }
    }
}
