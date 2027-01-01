//@ verify: fail
//@ check: fail --invariants

// The same for a function that reads the fields of a machine.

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

pure voted(m: Node, k: int): bool = m.votes[k];

invariant either: forall (m: Node) :: voted(m, 7) || !voted(m, 7);

test tc {
    system { Main, Node };
    main Main;
}
