//@ verify: pass
//@ check: pass

// A function with `send all` in it, called with different targets and payloads.

event eAsk: int;

machine Node {
    ignore eAsk;
}

machine Main {
    var nodes: set[machine];

    start state Ask {
        entry {
            nodes += (new Node());
            nodes += (new Node());
            Tell(nodes, 1);
        }
        ignore eAsk;
    }

    fun Tell(all: set[machine], n: int) {
        send all all, eAsk, n + 1;
    }
}

invariant targets_exist: forall (m: Main) :: !(null in m.nodes);
invariant asked: forall (e: eAsk) :: sent e || unsent e ==> e.payload == 2;

test tc { system { Main, Node }; main Main; }
