//@ mode: check
//@ buffer: queue=pass, perSender=pass, bag=pass
//@ engines: bugfinding, pex, pex+bfs, pex+iddfs, pex+exact, pex+symmetry

// A client with two timers knows which one ran out, also in a `receive`.

import std.{Timer, StartTimer, eTimeOut};

machine Client {
    var short: Timer;
    var long: Timer;

    start state S {
        entry {
            short = new Timer(this);
            long = new Timer(this);
            StartTimer(long);
            receive {
                case eTimeOut: (which: Timer) {
                    assert which == long;
                }
            }
            StartTimer(short);
        }
        on eTimeOut do (which: Timer) {
            assert which == short && which != long;
        }
    }
}

test tc {
    system { std.Timer };
    main Client;
}
