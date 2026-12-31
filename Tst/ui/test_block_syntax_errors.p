//@ mode: compile-fail

event eDone: int;

machine Driver(n: int) {
    entry { announce eDone, n; }
}

machine Plain {
    entry {}
}

spec Done observes eDone { ignore eDone; }

test tcCode {
    system { Driver };
    main Plain;
    var n: int; //~ ERROR E0010: a test contains only `system`, `main`, `check`, `define`, `reachable` and `expect violation`; code belongs in the machine that `main` names
    if (n > 0) { check Done; } //~ ERROR E0010: a test contains only `system`, `main`, `check`, `define`, `reachable` and `expect violation`
    check Done;
}

test tcTwice {
    system { Driver };
    main Plain;
    system { Plain }; //~ ERROR E0010: a test has only one `system`
    main Plain; //~ ERROR E0010: a test has only one `main`
    check Done;
}

test tcNoSystem { //~ ERROR E0010: test 'tcNoSystem' needs `system`, which names its machines: `system { Client, Server };`
    main Plain;
}

test tcNoMain { //~ ERROR E0010: test 'tcNoMain' needs `main`, which names the machine that starts: `main Driver;`
    system { Plain };
}

test tcEmptyArguments {
    system { Plain };
    main Plain(); //~ ERROR E0010: write no parentheses when there are no arguments
    check Done(); //~ ERROR E0010: write no parentheses when there are no arguments
}

test tcNoParameters() { //~ ERROR E0010: without parameters, there are no parentheses after the name
    system { Plain };
    main Plain;
    stop; //~ ERROR E0010: a test contains only `system`, `main`, `check`, `define`, `reachable` and `expect violation`
}

test tcNoValues(n: int in []) { //~ ERROR E0010: list at least one value for 'n'
    system { Driver };
    main Driver(n);
}

test tcNoType(n in [1]) { //~ ERROR E0010: expected ':', found 'in'
    system { Driver };
    main Driver(n);
}

test tcNoList(n: int) { //~ ERROR E0010: expected 'in', found ')'
    system { Driver };
    main Driver(n);
}

test tcWrongWord(n: int in [1]) when n > 0 { //~ ERROR E0010: expected '{', found identifier
    system { Driver };
    main Driver(n);
}

test tcMixed {
    system { Driver };
    main Driver(1, n = 2); //~ ERROR E0010: name every argument or none of them
}

test tcNoSemicolon {
    system { Driver } //~ ERROR E0011: expected ';' at the end of this line
    main Plain;
    check Done;
}

// The rest of the file is still read.
machine After {
    var n int; //~ ERROR E0010: expected ':' and a type, or '=' and a value, after 'var n'
}
