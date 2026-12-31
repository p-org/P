//@ verify: pass
//@ check: pass

// Only the targets get the message.

event eAsk;

machine Node {
    ignore eAsk;
}

machine Main {
    var nodes: set[machine];

    start state Ask {
        entry {
            nodes = Members();
            send all nodes, eAsk;
        }
    }
}

pure Members(): set[machine];

init-condition forall (m: machine) :: m in Members() ==> m is Node;

invariant members: forall (m: machine) :: m in Members() ==> m is Node;
invariant asked: forall (m: Main, node: machine) :: node in m.nodes ==> node is Node;
invariant to_nodes: forall (e: eAsk, m: machine) :: (sent e || unsent e) && e targets m ==> m is Node;

test tc {
    system { Main, Node };
    main Main;
    define Members() = {};
}
