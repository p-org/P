//@ verify: pass
//@ check: pass

// Reading the map could fail, so `send all` does that once, before the first send.

event eOne: int;

machine Main {
    var nodes: set[machine];
    var ids: map[int, int];

    start state Ask {
        entry {
            nodes = {this};
            ids[3] = 1;
            send all nodes, eOne, ids[3];
        }
        ignore eOne;
    }
}

invariant real: forall (m: Main) :: !(null in m.nodes);
invariant one: forall (e: eOne) :: sent e || unsent e ==> e.payload == 1;

test tc { system { Main }; main Main; }
