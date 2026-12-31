//@ mode: check
//@ buffer: queue=pass, perSender=pass, bag=pass
//@ engines: bugfinding, pex, pex+bfs, pex+iddfs, pex+exact, pex+symmetry, pex+scalarset

// An action happens only in its own state, while its condition holds, and never while the machine
// is in the middle of a handler or waits in `receive`.

event eGo;
event eAnswer;

machine Echo {
    start state S {
        on eGo do {
            send creator, eAnswer;
        }

        entry (c: machine) {
            creator = c;
        }
    }

    var creator: machine;
}

machine Main {
    var echo: machine;
    var busy: bool;
    var left: int;
    var count: int;

    start state First {
        entry {
            left = 2;
            echo = new Echo(this);
        }

        fair action step when left > 0 {
            assert !busy, "in the middle of a handler";
            assert left > 0, "although its condition is false";
            left = left - 1;
            busy = true;
            send echo, eGo;
            receive {
                case eAnswer: {}
            }
            busy = false;
        }

        fair action leave when left == 0 {
            goto Second;
        }

        exit {
            count = count + 1;
        }
    }

    state Second {
        entry {
            assert count == 1, "left the first state once";
        }

        action inSecond when count < 3 {
            assert left == 0, "in the wrong state";
            count = count + 1;
        }
    }
}

test tc [main = Main]: { Main, Echo };
