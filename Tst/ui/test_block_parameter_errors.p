//@ mode: compile-fail

param limit: int;

machine Driver(n: int) {
    entry { print format("{0}", n); }
}

machine ReadsLimit {
    entry { print format("{0}", limit); }
}

machine Plain {
    entry {}
}

fun Three(): int {
    return 3;
}

test tcSameTwice(n: int in [1], n: int in [2]) { //~ ERROR E0410: duplicate param 'n' in test
    system { Driver };
    main Driver(n);
}

test tcValueType(n: int in [1, true]) { //~ ERROR E0410: param value does not match declared type of 'n'
    system { Driver };
    main Driver(n);
}

test tcSameValue(n: int in [1, 2, 1]) { //~ ERROR E0410: duplicate value '1' in param 'n'
    system { Driver };
    main Driver(n);
}

test tcNever(n: int in [1, 2]) where n > 2 { //~ ERROR E0410: test 'tcNever' never runs: its condition excludes every combination of values
    system { Driver };
    main Driver(n);
}

test tcDivision(n: int in [0]) where 1 / n > 0 { //~ ERROR E0410: division by zero in `where` condition
    system { Driver };
    main Driver(n);
}

test tcCall(n: int in [3]) where n == Three() { //~ ERROR E0410: unsupported expression in `where` condition
    system { Driver };
    main Driver(n);
}

test tcCoverTooMany(n: int in [1]) cover 2 { //~ ERROR E0411: `cover 2` needs a number from 1 to 1, the number of parameters
    system { Driver };
    main Driver(n);
}

test tcCoverNone(n: int in [1]) cover 0 { //~ ERROR E0411: `cover 0` needs a number from 1 to 1, the number of parameters
    system { Driver };
    main Driver(n);
}

test tcCoverWithout cover 1 { //~ ERROR E0411: `cover` is for tests with parameters
    system { Plain };
    main Plain;
}

// The parameter of a test is not the global one.
test tcGlobal(n: int in [1]) { //~ ERROR E0410: test 'tcGlobal' gives no value to global param 'limit', which 'ReadsLimit' reads
    system { ReadsLimit };
    main ReadsLimit;
}
