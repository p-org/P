//@ mode: compile-pass
//@ verify-fmt: true
//@ verify-lsp: true

event ePing: int;

machine Node {
    var forall: bool;
    var exists: map[int, bool];

    start state Ready {
        entry {
            forall = true;
            exists[1] = forall;
            send this, ePing, 1;
        }

        on ePing do (k: int) {
            if (k in exists) {
                forall = exists[k];
            }
        }
    }
}

theorem node_safety {
    invariant all_ready: forall (x: Node) :: stateOf(x) == 0;
}
