//@ mode: lint
//@ verify-lsp: true

// A test runs only the specs that it checks, so one without 'check' may be a mistake.

event eDone;

machine Driver {
    entry {
        announce eDone;
    }
}

spec Quiet observes eDone {
    ignore eDone;
}

test tcNoSpec { //~ WARN: test 'tcNoSpec' checks no spec
    system { Driver };
    main Driver;
}

test tcOneSpec {
    system { Driver };
    main Driver;
    check Quiet;
}

// The older form says nothing.
test tcOld [main=Driver]: { Driver };
