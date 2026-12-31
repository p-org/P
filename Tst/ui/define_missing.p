//@ mode: compile-fail
// A test, or its driver, defines all that its machines, specs, arguments and definitions use.

event eGo;
event eSeen: int;
pure weight(n: int): int;
pure isHeavy(n: int): bool = weight(n) > limit;
pure unused(n: int): int;
const limit: int;
const count: int;
const other: int;

fun check_weight(n: int) { assert isHeavy(n); }

machine Worker {
    start state Init { on eGo do { check_weight(3); announce eSeen, 3; } }
}

machine Driver(n: int) {
    start state Init {
        entry {
            if (n > 0) { define count = n; }
            send new Worker(), eGo;
        }
    }
}

spec S(m: int) observes eSeen {
    start state Init { on eSeen do (n: int) { assert n < count + other; } }
}

test tcNothing { //~ ERROR E0414: test 'tcNothing' does not define 'weight', which 'Worker' uses
//~ ERROR E0414: test 'tcNothing' does not define 'limit', which 'Worker' uses
//~ ERROR E0414: test 'tcNothing' does not define 'other', which 'S' uses
    system { Driver, Worker };
    main Driver(3);
    check S(3);
}

// The driver defines something with a name that nobody defines.
machine Chain {
    start state Init {
        entry {
            define weight(n) = n + other;
            send new Worker(), eGo;
        }
    }
}

test tcDriverChain { //~ ERROR E0414: test 'tcDriverChain' does not define 'other', which 'Chain' uses
    system { Chain, Worker };
    main Chain;
    define limit = 3;
}

test tcChain { //~ ERROR E0414: test 'tcChain' does not define 'other', which the definition of 'weight' uses
    system { Driver, Worker };
    main Driver(3);
    define weight(n) = n + other;
    define limit = 3;
}

test tcArgument {
    system { Driver, Worker };
    main Driver(count);
    check S(weight(3));
    define weight(n) = count; //~ ERROR E0414: the arguments in test 'tcArgument' need 'count', and the test does not define it
    define limit = 3;
    define other = 3;
}

test tcBoth {
    system { Driver, Worker };
    main Driver(3);
    define weight(n) = n;
    define limit = 3;
    define count = 4; //~ ERROR E0413: 'count' is defined by the test and by its driver 'Driver'
}

test tcGood {
    system { Driver, Worker };
    main Driver(3);
    check S(weight(3));
    define weight(n) = n;
    define limit = 3;
    define other = 4;
}
