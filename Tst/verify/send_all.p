//@ verify: pass
//@ check: pass

// The proof knows without a loop invariant which messages a `send all` has sent: which event, and
// with which payload.

event eAsk: (from: machine, ballot: int);
event eStop;

machine Main {
    var nodes: set[machine];
    var ballot: int;
    var stopped: bool;

    start state Ask {
        entry {
            nodes = {this};
            ballot += 1;
            send all nodes, eAsk, (from = this, ballot = ballot);
        }
        on eAsk do (ask) {
            stopped = true;
            send all nodes, eStop;
        }
        ignore eStop;
    }
}

invariant real: forall (m: Main) :: !(null in m.nodes);
invariant positive: forall (m: Main) :: m.ballot >= 0;
invariant asked: forall (e: eAsk) :: sent e || unsent e ==> e.ballot > 0 && e.from is Main;
invariant stops: forall (e: eStop) :: sent e || unsent e ==> exists (m: Main) :: m.stopped;

test tc { system { Main }; main Main; }
