//@ mode: check
//@ buffer: queue=pass, perSender=pass, bag=pass

// A log on one machine relies on the order in which messages arrive, also from different senders.
// Its annotation says so, and then the default of the test makes no difference.

event eAppend: int;
event eTurn: machine;

machine Log [buffer = queue] {
    var last: int;

    start state S {
        on eAppend do (n: int) {
            assert n == last + 1, f"{n} after {last}";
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

test tc {
  system { Main, Second, Log };
  main Main;
}
