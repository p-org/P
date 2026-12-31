//@ mode: compile-fail
// A definition only reads. It can stand only in a test and in the part of the driver that runs
// before all other machines.

event eGo;
event eSeen: int;
pure weight(n: int): int;
pure helper(): machine;
const top: int;
pure twice(n: int): int = 2 * n;
fun size(): int { return 3; }
fun define_all() { define top = 1; }

machine Other {
    start state Init {
        entry { define_top(); }
        on eGo do { define top = 3; }
    }
    fun define_top() { define_all(); }
}

machine Driver {
    var n: int;
    start state Init {
        entry {
            define weight(n1) = choose(n1); //~ ERROR E0413: a definition cannot make a choice
            define helper() = new Other(); //~ ERROR E0413: a definition cannot create a machine
            define top = size(); //~ ERROR E0413: a definition can call only `pure` functions, and 'size' is a `fun`
            define weight(n1) = twice(n1) + mine(); //~ ERROR E0413: a definition can call only `pure` functions, and 'mine' is a `fun`
            define top = if ($) 1 else 2; //~ ERROR E0413: a definition cannot make a choice
            n = top;
            send new Other(), eGo;
        }
    }
    fun mine(): int { return n; }
}

spec S observes eSeen {
    start state Init {
        entry { define top = 3; } //~ ERROR E0413: a spec cannot define anything; the test or its driver does that
        on eSeen do { }
    }
}

test tcOne {
    system { Driver, Other };
    main Driver;
    define top = size(); //~ ERROR E0413: a definition can call only `pure` functions, and 'size' is a `fun`
    define weight(n) = choose(3); //~ ERROR E0413: a definition cannot make a choice
}
