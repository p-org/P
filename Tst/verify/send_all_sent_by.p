//@ verify: pass
//@ check: pass
// The messages of a `send all` come from the machine that runs it.

event eAsk: int;

machine Node {
    ignore eAsk;
}

machine Main {
    var nodes: set[machine];

    start state Ask {
        entry {
            nodes += (new Node());
            send all nodes, eAsk, 1;
            tell(2);
        }
        ignore eAsk;
    }

    fun tell(n: int) {
        send all nodes, eAsk, n;
    }
}

invariant targets_exist: forall (m: Main) :: !(null in m.nodes);
invariant from_main: forall (e: eAsk) :: sent e || unsent e ==> exists (m: Main) :: e sentBy m;
invariant not_from_nodes: forall (e: eAsk, n: Node) :: sent e || unsent e ==> !(e sentBy n);

test tc {
    system { Main, Node };
    main Main;
}
