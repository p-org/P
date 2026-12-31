//@ verify: pass
//@ check: pass

// What one `send all` has sent says nothing about the messages of the other.

event eOne: int;

machine Main {
    var nodes: set[machine];

    start state Ask {
        entry {
            nodes = {this};
            send all nodes, eOne, 1;
            send all nodes, eOne, 2;
        }
        ignore eOne;
    }
}

invariant real: forall (m: Main) :: !(null in m.nodes);
invariant one: forall (e: eOne) :: sent e || unsent e ==> e.payload == 1 || e.payload == 2;

test tc { system { Main }; main Main; }
