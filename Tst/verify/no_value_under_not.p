//@ verify: fail
//@ check: fail --invariants

// Nor does `!` turn a missing value into `true`.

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

invariant nobody: forall (m: Node) :: !(m.votes[7] && m.votes[8]);

test tc {
    system { Main, Node };
    main Main;
}
