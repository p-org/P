//@ verify: fail
//@ check: fail --invariants

// The log is empty at first.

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

invariant same: forall (m: Node) :: m.log[0] == m.log[0];

test tc {
    system { Main, Node };
    main Main;
}
