//@ mode: compile-fail
// How a definition is written, and where it can stand.

event eGo;
pure weight(n: int): int;
const top: int;
const noType; //~ ERROR E0010: a constant without a value needs a type: `const noType: int;`

define top = 3; //~ ERROR E0010: `define` goes in a test or in the code of its driver

fun helper() {
    define = 3;
    define weight(n; //~ ERROR E0010: expected ')', found ';'
    define weight(n) 3; //~ ERROR E0010: expected '=', found integer literal
    define top; //~ ERROR E0010: expected '=', found ';'
    define weight(n): int = 3; //~ ERROR E0010: the declaration of 'weight' says what type it has; remove this one
    define weight(n) = 3 //~ ERROR E0011: expected ';' at the end of this line
}

machine M {
    define top = 3; //~ ERROR E0010: `define` goes in a test or in the code of its driver
    start state Init { on eGo do { } }
}

test tcOne {
    system { M };
    main M;
    define top: int = 3; //~ ERROR E0010: the declaration of 'top' says what type it has; remove this one
    define top = ; //~ ERROR E0010: expected expression, found ';'
    let top = 3; //~ ERROR E0010: a test contains only `system`, `main`, `check`, `define`, `reachable` and `expect violation`; code belongs in the machine that `main` names
}
