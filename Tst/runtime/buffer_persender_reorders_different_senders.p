//@ mode: check
//@ buffer: queue=bug(AssertionFailure), perSender=bug(AssertionFailure), bag=bug(AssertionFailure)
//@ expect-message: from Main
//@ verify-replay: true
//@ verify-shrink: true

// Two connections: the message of `Second` can overtake those of `Main`, although `Main` sent first.

event eAppend: int;
event eTurn: machine;

machine Log [buffer = perSender] {
    var last: int;

    start state S {
        on eAppend do (n: int) {
            assert n == last + 1, format("{0} after {1}, which is from Main", n, last);
            last = n;
        }
    }
}

machine Second {
    start state S {
        on eTurn do (log: machine) {
            send log, eAppend, 3;
        }
    }
}

machine Main {
    start state S {
        entry {
            var log: machine;
            var second: machine;
            log = new Log();
            second = new Second();
            send log, eAppend, 1;
            send log, eAppend, 2;
            send second, eTurn, log;
        }
    }
}

test tc [main=Main]: { Main, Second, Log };
