//@ mode: compile-fail
//@ flags: --collecting

machine Main {
    var n: int;
    start state S {
        entry {
            n + 1; //~ ERROR E0010: expected '=' or an operator such as '+=' after the variable, found '+'
            n += ; //~ ERROR E0010: expected expression
            n *= 2 //~ ERROR E0011: expected ';' at the end of this line
            n = 1;
            n %= (2; //~ ERROR E0010: expected
            n = 1;
        }
    }
}
