//@ verify: fail
//@ check: fail --invariants

// At first, `n` is 0.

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

invariant same: forall (m: Node) :: 10 / m.n == 10 / m.n;

test tc {
    system { Main, Node };
    main Main;
}
