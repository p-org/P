//@ mode: check
//@ expect: bug(AssertionFailure)
//@ engines: pex, pex+scalarset, pex+exact, pex+dpor
// The coordinator compares numbers that arrive in one message with a machine. That does not tell
// the workers apart, so --scalarset may treat them as equal. It must still find the bug: a worker
// can send twice before another one sends, so that round 2 comes before round 1.

event eGo;
event eDone: (from: machine, round: int);

machine Worker {
    var boss: machine;
    var round: int;

    start state S {
        entry (x: machine) {
            boss = x;
            send this, eGo;
        }
        on eGo do {
            round = round + 1;
            send boss, eDone, (from = this, round = round);
            if (round < 2) {
                send this, eGo;
            }
        }
    }
}

machine Main {
    var last: int;

    start state S {
        entry {
            var i: int;
            while (i < 3) {
                new Worker(this);
                i = i + 1;
            }
        }
        on eDone do (m: (from: machine, round: int)) {
            assert m.round >= last, "an earlier round arrived later";
            last = m.round;
        }
    }
}

test tc [main = Main]: { Main, Worker };
