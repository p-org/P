//@ mode: compile-fail
//@ verify-lsp: true

event eAdd: int;

machine Counter {
    var count: int;
    start state Counting {
        on eAdd do (n: int) {
            count += n;
        }
    }
}

machine Driver {
    start state Init {
        entry {
            send new Counter(), eAdd, 1;
        }
    }
}

spec Positive observes eAdd {
    start state Watching {
        on eAdd do (n: int) {
            assert n > 0;
        }
    }
}

spec Small observes eAdd {
    start state Watching {
        on eAdd do (n: int) {
            assert n < 10;
        }
    }
}

scenario Adds observes eAdd {
    start state Waiting {
        on eAdd goto Done;
    }

    cold state Done {
        ignore eAdd;
    }
}

specs All = Positive, Small;

invariant positive: forall (c: Counter) :: c.count >= 0;

lemma Sizes {
    invariant small: forall (c: Counter) :: c.count < 10;
    invariant tiny: forall (c: Counter) :: c.count < 3;
}

axiom one: 1 == 1;

reachable done: exists (c: Counter) :: c.count == 1;

test tcTypo {
    system { Counter };
    main Driver;
    check Positive;
    expect violation positiv; //~ ERROR E0415: there is no invariant or spec 'positiv'
}

test tcAxiom {
    system { Counter };
    main Driver;
    check Positive;
    expect violation one; //~ ERROR E0415: there is no invariant or spec 'one'
}

test tcReachableIsNoClaim {
    system { Counter };
    main Driver;
    check Positive;
    expect violation done; //~ ERROR E0415: there is no invariant or spec 'done'
}

test tcNotChecked {
    system { Counter };
    main Driver;
    check Positive;
    expect violation Small; //~ ERROR E0415: the test does not check 'Small', so it cannot violate it
}

test tcMachine {
    system { Counter };
    main Driver;
    check Positive;
    expect violation Counter; //~ ERROR E0415: 'Counter' is a machine, which nothing can violate
}

test tcScenario {
    system { Counter };
    main Driver;
    check Adds;
    expect violation Adds; //~ ERROR E0415: 'Adds' is a scenario, which nothing can violate
}

test tcLemma {
    system { Counter };
    main Driver;
    check Positive;
    expect violation Sizes; //~ ERROR E0415: 'Sizes' is a group, and a test expects one violation
}

test tcSpecs {
    system { Counter };
    main Driver;
    check All;
    expect violation All; //~ ERROR E0415: 'All' is a group, and a test expects one violation
}

test tcBoth {
    system { Counter };
    main Driver;
    reachable added: exists (c: Counter) :: c.count == 1; //~ ERROR E0415: a test that expects a violation ends when it finds one
    expect violation positive;
}

// A spec of a group is fine, if the test checks the group.
test tcMember {
    system { Counter };
    main Driver;
    check All;
    expect violation Small;
}
