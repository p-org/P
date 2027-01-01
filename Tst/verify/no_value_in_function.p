//@ verify: fail
//@ check: fail --invariants

// The function fails for a missing key, and so does the invariant that calls it.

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

pure at(m: map[int, bool], k: int): bool = m[k];

invariant either: forall (m: Node) :: at(m.votes, 7) || !at(m.votes, 7);

test tc {
    system { Main, Node };
    main Main;
}
