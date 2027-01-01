//@ mode: check
//@ buffer: queue=pass, perSender=pass, bag=pass
//@ engines: bugfinding, pex, pex+dpor, pex+ample, pex+symmetry, pex+scalarset, pex+bfs, pex+iddfs, pex+exact

// The nodes talk over a network that reorders, and each of them writes to a disk that does not.
// A node answers only after its disk has the value, so the client never reads an old one.

event eWrite: (from: machine, n: int);
event eWritten: int;
event eStore: int;
event eLoad: machine;
event eLoaded: int;

machine Disk [buffer = queue] {
    var value: int;

    start state S {
        on eStore do (n: int) {
            value = n;
        }
        on eLoad do (who: machine) {
            send who, eLoaded, value;
        }
    }
}

machine Node [buffer = bag] {
    var disk: machine;
    var stored: int;

    start state S {
        entry {
            disk = new Disk();
        }
        on eWrite do (m: (from: machine, n: int)) {
            // Taken in any order; an old write must not replace a new one.
            if (m.n > stored) {
                stored = m.n;
                send disk, eStore, m.n;
                send disk, eLoad, this;
                receive {
                    case eLoaded (n: int) {
                        assert n == m.n, "the disk returned an old value";
                    }
                }
            }
            send m.from, eWritten, m.n;
        }
    }
}

machine Main [buffer = perSender] {
    var answers: int;

    start state S {
        entry {
            var i: int;
            var a: machine;
            var b: machine;
            a = new Node();
            b = new Node();
            while (i < 2) {
                i = i + 1;
                send a, eWrite, (from = this, n = i);
            }
            send b, eWrite, (from = this, n = 1);
        }
        on eWritten do (n: int) {
            answers = answers + 1;
            assert answers <= 3;
        }
    }
}

test tc {
  system { Main, Node, Disk };
  main Main;
}
