//@ mode: compile-fail
// A definition uses a global parameter, so each test has to give it a value.

param N: int;
const top: int;

machine Driver {
    start state Init {
        entry {
            define top = N;
        }
    }
}

test tcNothing { //~ ERROR E0410: test 'tcNothing' gives no value to global param 'N', which 'Driver' reads
    system { Driver };
    main Driver;
}

test param (N in [4]) tcGood [main = Driver]: { Driver };
