//@ mode: compile-fail
// Only the driver of a test defines something, before any other machine runs.

event eGo;
event eSeen: int;
pure weight(n: int): int;
const top: int;
fun define_all() { define top = 1; }

machine Other {
    start state Init {
        entry { define_top(); }
        on eGo do { define top = 3; } //~ ERROR E0413: 'Other' defines 'top', but only a test and its driver can do that
    }
    fun define_top() { define_all(); }
}

machine Driver {
    start state Init {
        entry {
            var other = new Other();
            define weight(n) = n;
            send other, eGo;
            define weight(n) = n + 1;
            define_all();
        }
        on eSeen do { define weight(n) = n; }
    }
}

test tcOne {
    system { Driver, Other };
    main Driver;
}

// The same error is not reported for each test.
test tcTwo {
    system { Driver, Other };
    main Driver;
}
