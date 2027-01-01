//@ verify: fail
//@ check: fail --invariants

// The left side of `==>` is evaluated first.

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

invariant known: forall (m: Node) :: m.votes[3] ==> m.n >= 0;

test tc {
    system { Main, Node };
    main Main;
}
