//@ verify: fail
//@ check: fail --invariants

// Without the key 3 there is nothing to compare, so neither side is true.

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

invariant either: forall (m: Node) :: m.votes[3] == true || m.votes[3] == false;

test tc {
    system { Main, Node };
    main Main;
}
