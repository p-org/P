//@ mode: compile-fail

// Each mistake gives one error, and the declarations after it are still read.
event eGo;

machine A {
    ignore eGo;
}

specs = S; //~ ERROR E0010: expected identifier, found '='
specs One S; //~ ERROR E0010: expected '=', found identifier
specs Two = ; //~ ERROR E0010: expected identifier, found ';'
specs Three = S, ; //~ ERROR E0010: expected identifier, found ';'
specs Four = S T; //~ ERROR E0011: expected ';', found identifier
specs Five = S(; //~ ERROR E0010: expected expression, found ';'
specs Six = S in M; //~ ERROR E0011: expected ';', found 'in'

module M1 = replace A in M; //~ ERROR E0010: expected 'with', found 'in'
module M2 = replace A with in M; //~ ERROR E0010: reserved keyword 'in' cannot be used as an identifier
module M3 = replace A with A M; //~ ERROR E0010: expected 'in', found identifier
module M4 = replace with A in M; //~ ERROR E0011: expected ';', found 'with'

test tcA {
    system { A };
    main A;
    check S in; //~ ERROR E0010: expected module expression, found ';'
    check in M; //~ ERROR E0010: reserved keyword 'in' cannot be used as an identifier
    check S, in M; //~ ERROR E0010: reserved keyword 'in' cannot be used as an identifier
    check S in M, T; //~ ERROR E0010: several modules are joined with `union`: `union A, B`
}

test tcCommas {
    system { A }, M; //~ ERROR E0010: several modules are joined with `union`: `union A, B`
    main A;
    check S in { A }, M, { A }; //~ ERROR E0010: several modules are joined with `union`: `union A, B`
}

machine Swapped [buffer = bag] (n: int) { //~ ERROR E0010: the parameters come before `[buffer = ...]`
}

machine SwappedEmpty [buffer = bag] () { //~ ERROR E0010: without parameters, there are no parentheses after the name
}

machine Twice(n: int) [buffer = bag] (m: int) { //~ ERROR E0010: expected '{', found '('
}

machine After {
    var n int; //~ ERROR E0010: expected ':' and a type, or '=' and a value, after 'var n', found 'int'
}
