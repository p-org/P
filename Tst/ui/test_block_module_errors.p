//@ mode: compile-fail

event eDone: int;
event eNever;

machine Driver(n: int) {
    entry { announce eDone, n; }
}

machine Plain {
    entry {}
}

machine WithEntry {
    start state S {
        entry (n: int) {}
    }
}

spec AtMost(most: int) observes eDone { ignore eDone; }

spec Done observes eDone { ignore eDone; }

spec Never observes eNever { ignore eNever; }

module Checked = assert Done in { Driver };

test tcMainIsSpec {
    system { Driver };
    main Done; //~ ERROR E0406: main machine 'Done' cannot be a spec or scenario monitor
}

test tcNoSuchMain {
    system { Driver };
    main Nobody; //~ ERROR E0406: undefined main machine 'Nobody'
}

test tcCheckMachine {
    system { Driver };
    main Driver(1);
    check Plain; //~ ERROR E0401: 'Plain' is not a spec or scenario monitor
}

test tcNoSuchSpec {
    system { Driver };
    main Driver(1);
    check Nothing; //~ ERROR E0107: undefined spec/scenario monitor 'Nothing'
}

test tcTwice {
    system { Driver };
    main Driver(1);
    check Done, AtMost(1), AtMost(2);
    check Done; //~ ERROR E0401: the test already checks 'Done'
}

test tcNotSent {
    system { Driver };
    main Driver(1);
    check Never; //~ ERROR E0401: monitor 'Never' observes event 'eNever', which no machine in the monitored module can send or announce
}

test tcAssertInSystem {
    system Checked; //~ ERROR E0401: `system` only names machines, but this module also attaches specs with `assert`
    main Driver(1);
}

test tcOldForm [main = Driver]: { Driver }; //~ ERROR E0406: main machine 'Driver' has parameters, so the test needs the form `test T { system M; main Driver(...); }`

test tcOldAssert [main = Plain]: assert AtMost in { Plain, Driver }; //~ ERROR E0401: spec 'AtMost' has parameters

test tcOldEntry {
    system { Plain };
    main WithEntry; //~ ERROR E0406
}
