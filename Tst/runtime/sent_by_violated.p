//@ mode: check
//@ flags: --invariants
//@ engines: bugfinding, pex, pex+dpor, pex+ample, pex+symmetry, pex+scalarset, pex+bfs, pex+iddfs, pex+exact
//@ buffer: queue=bug(InvariantViolation), perSender=bug(InvariantViolation), bag=bug(InvariantViolation)
//@ expect: bug(InvariantViolation)
//@ expect-message: Invariant 'only_first' is false for e = eDone from Worker(2) to Main(0) (received)
//@ verify-replay: true
// The violation shows only after the target has taken the message, and it depends on the sender.

event eDone;
event eStart: Main;

machine Worker {
    ignore eDone;
    on eStart do (boss) {
        send boss, eDone;
    }
}

machine Main {
    var first: Worker;
    var second: Worker;
    var done: int;

    start state Init {
        entry {
            first = new Worker();
            second = new Worker();
            send first, eStart, this;
            send second, eStart, this;
        }
        on eDone do {
            done += 1;
        }
    }
}

invariant only_first: forall (e: eDone, m: Main) :: received(e) && m.done == 1 ==> !(e sentBy m.second); //~ BUG

test tc {
    system { Main, Worker };
    main Main;
}
