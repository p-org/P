//@ mode: compile-fail
//@ flags: --strict-errors

event ePing: int;

machine StrictStop {
    var count: int;

    start state Init {
        on eMissingFirst do { //~ ERROR E0103: undefined event
            count = true;
            unknownVar = 42;
        }
    }
}
