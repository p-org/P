//@ mode: compile-fail
// The values of a test's parameters are known before the test defines anything.

const top: int;
const known: int = 3;

machine M(n: int) {
    start state Init { entry { assert n < top; } }
}

test tcOne(n: int in [1, top]) { //~ ERROR E0410: a test gives 'top' its value after it has chosen its parameters
    system { M };
    main M(n);
    define top = n;
}

test tcTwo(n: int in [1, known]) where (n < top) { //~ ERROR E0410: a test gives 'top' its value after it has chosen its parameters
    system { M };
    main M(n);
    define top = n;
}
