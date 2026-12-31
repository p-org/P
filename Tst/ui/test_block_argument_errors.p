//@ mode: compile-fail

event eDone: int;

param limit: int;

machine Driver(n: int, strict: bool) {
    entry { announce eDone, n; }
}

machine Plain {
    entry {}
}

spec AtMost(most: int) observes eDone { ignore eDone; }

spec Done observes eDone { ignore eDone; }

test tcMissing {
    system { Driver };
    main Driver; //~ ERROR E0202: no value for 'n', 'strict' of machine 'Driver'
    check AtMost; //~ ERROR E0202: no value for 'most' of spec 'AtMost'
}

test tcTooMany {
    system { Driver };
    main Driver(1, true, 2); //~ ERROR E0202: incorrect argument count: expected 2, found 3
    check Done(1); //~ ERROR E0202: spec 'Done' has no parameters
}

test tcTypes {
    system { Driver };
    main Driver(true, false); //~ ERROR E0201: type mismatch: expected 'int', found 'bool'
    check AtMost(most = "a"); //~ ERROR E0201: type mismatch: expected 'int', found 'string'
}

test tcNames {
    system { Driver };
    main Driver(m = 1, strict = true); //~ ERROR E0102: machine 'Driver' has no parameter 'm'
    check AtMost(n = 1); //~ ERROR E0102: spec 'AtMost' has no parameter 'n'
}

test tcUnknown(n: int in [1]) where k > 0 { //~ ERROR E0102: undefined identifier 'k'
    system { Driver };
    main Driver(m, true); //~ ERROR E0102: undefined identifier 'm'
}

test tcWhere(n: int in [1]) where n { //~ ERROR E0201: a `where` condition is a 'bool', but this has type 'int'
    system { Driver };
    main Driver(n, true);
}

test tcParameterType(name: string in [1]) { //~ ERROR E0410: a test parameter is a 'bool' or an 'int', not a 'string'
    system { Plain };
    main Plain;
}

// A test parameter would hide the global one.
test tcSameName(limit: int in [1]) { //~ ERROR E0101: test parameter 'limit' conflicts with global param of the same name
    system { Plain };
    main Plain;
}
