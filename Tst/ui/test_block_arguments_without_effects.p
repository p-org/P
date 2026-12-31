//@ mode: compile-fail

// The arguments in a test are values: computing them does nothing else.

event eDone: int;

param limit: int;

machine Driver(n: int) {
    entry { announce eDone, n; }
}

spec AtMost(most: int) observes eDone { ignore eDone; }

fun Any(): int {
    return choose(3);
}

fun Loud(n: int): int {
    announce eDone, n;
    return n;
}

fun Twice(n: int): int {
    var twice: int;
    twice = n + n;
    return twice;
}

test tcChoice {
    system { Driver };
    main Driver(choose(3)); //~ ERROR E0412: the arguments in a test only use constants and its parameters, but this makes a choice
    check AtMost(Any()); //~ ERROR E0412: the arguments in a test only use constants and its parameters, but this makes a choice
}

test tcAnnounce {
    system { Driver };
    main Driver(Loud(2)); //~ ERROR E0412: the arguments in a test only use constants and its parameters, but this announces an event
}

test tcGlobalParam {
    system { Driver };
    main Driver(limit); //~ ERROR E0412: the arguments in a test only use constants and its parameters, but this reads the global param 'limit'
}

test tcFine(n: int in [1]) {
    system { Driver };
    main Driver(Twice(n));
    check AtMost(Twice(n) + 1);
}
