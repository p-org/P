//@ verify: fail
//@ check: fail --invariants

// The body of a query is evaluated for every element.

event eAdd: int;

machine Node {
    var votes: map[int, bool];
    var log: seq[int];
    var n: int;

    on eAdd do (k) {
        votes[k] = true;
        log.append(k);
        n = n + 1;
    }
}

machine Main {
    entry {
        var node = new Node();
        send node, eAdd, 3;
        send node, eAdd, 12;
    }
    ignore eAdd;
}

invariant either: forall (m: Node) :: forall (k in {1, 2}) :: m.votes[k] || !m.votes[k];

test tc {
    system { Main, Node };
    main Main;
}
