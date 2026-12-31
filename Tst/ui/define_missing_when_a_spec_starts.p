//@ mode: compile-fail
// The specs of a test start before its driver, so what they use there has to be in the test.
event eSeen: int;
const top: int;
const name: string;
pure weight(n: int): int;
pure twice(n: int): int = 2 * weight(n); //~ ERROR E0414: 'Entry' needs 'weight' when it starts, and test 'tcEntry' does not define it
//~ HELP add `define weight(n) = ...;` to the test; its driver runs later

fun first(): int {
    return twice(1);
}

spec Entry observes eSeen {
    var seen: int;

    start state Init {
        entry {
            seen = first();
        }
        on eSeen do (n: int) {
            assert n < top;
        }
    }
}

spec Exit observes eSeen {
    var text: string;

    start state Init {
        entry {
            goto Next;
        }
        exit {
            text = name; //~ ERROR E0414: 'Exit' needs 'name' when it starts, and test 'tcExit' does not define it
            //~ HELP add `define name = ...;` to the test; its driver runs later
        }
    }

    state Next {
        on eSeen do (n: int) {
            assert n < top;
        }
    }
}

spec Later observes eSeen {
    var seen: int;
    var text: string;

    start state Init {
        entry {
            goto Next;
        }
    }

    state Next {
        entry {
            seen = top; //~ ERROR E0414: 'Later' needs 'top' when it starts, and test 'tcLater' does not define it
            //~ HELP add `define top = ...;` to the test; its driver runs later
        }
        exit {
            text = name;
        } // the driver has defined it when this runs
        on eSeen goto Next;
    }
}

machine Driver {
    start state Init {
        entry {
            define top = 3;
            define weight(n) = n;
            define name = "a";
            announce eSeen, 1;
        }
    }
}

machine Other {
    start state Init {
        entry {
            announce eSeen, 1;
        }
    }
}

test tcEntry {
    system { Driver };
    main Driver;
    check Entry;
}

test tcExit {
    system { Driver };
    main Driver;
    check Exit;
}

test tcLater {
    system { Driver };
    main Driver;
    check Later;
}

test tcGood {
    system { Other };
    main Other;
    check Entry, Exit, Later;
    define top = 3;
    define weight(n) = n;
    define name = "b";
}
