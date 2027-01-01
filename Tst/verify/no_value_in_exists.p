//@ verify: fail
//@ check: fail --invariants

// An `exists` also needs a value for the elements that do not make it true.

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

invariant some: forall (m: Node) :: exists (k: int) :: k in {1, 2} && (k > 0 || m.votes[k]);

invariant other: forall (m: Node) :: exists (k: int) :: k in {1, 2} && (m.votes[k] || k > 0);

test tc {
    system { Main, Node };
    main Main;
}
