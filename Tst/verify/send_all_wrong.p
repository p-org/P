//@ verify: fail
//@ check: skip

// The number that it sends is not positive.

event eAsk: int;

machine Main {
    var nodes: set[machine];
    var ballot: int;

    start state Ask {
        entry {
            nodes = {this};
        }
        on eAsk do (n) {
            send all nodes, eAsk, n - 1;
        }
    }
}

invariant real: forall (m: Main) :: !(null in m.nodes);
invariant asked: forall (e: eAsk) :: sent e || unsent e ==> e.payload > 0;

test tc { system { Main }; main Main; }
