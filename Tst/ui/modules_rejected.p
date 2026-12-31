//@ mode: compile-fail

// Mistakes that are found while names and types are checked.
event eGo: int;

machine Driver {
    entry {
        announce eGo, 1;
    }
}

spec S observes eGo {
    ignore eGo;
}

spec AtMost(most: int) observes eGo {
    ignore eGo;
}

specs Good = S, AtMost(1);
specs Good = S; //~ ERROR E0101: duplicate spec group declaration 'Good'
specs S = AtMost(1); //~ ERROR E0101: duplicate spec group declaration 'S'
specs Driver = S; //~ ERROR E0101: duplicate spec group declaration 'Driver'
specs NoArguments = AtMost; //~ ERROR E0202: no value for 'most' of spec 'AtMost'
specs WrongType = AtMost(true); //~ ERROR E0201: type mismatch: expected 'int', found 'bool'
specs TooMany = AtMost(1, 2); //~ ERROR E0202: incorrect argument count: expected 1, found 2
specs NoParameters = S(1); //~ ERROR E0202: spec 'S' has no parameters
specs WrongName = AtMost(least = 1); //~ ERROR E0102: spec 'AtMost' has no parameter 'least'
specs TestParameter = AtMost(n); //~ ERROR E0102: undefined identifier 'n'

test tcA(n: int in [1]) {
    system { Driver };
    main Driver;
    check Good(1), AtMost(n); //~ ERROR E0202: 'Good' is a group of specs, without parameters
}
