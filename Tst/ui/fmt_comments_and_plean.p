//@ mode: compile-pass
//@ verify-fmt: true

// Leading file header comment preserved by formatter.
event ePing: int;
ghost event eGhostLog: int; /* inline block comment */

paxiom quorum_nonempty: true;
init-holds forall (n: Node) :: stateOf(n) == 0;

/* Multi-line
   block comment above machine */
machine Node {
    ghost var traceLog: seq[int]; // trailing field comment
    var counter: int;

    start state Idle {
        entry {
            var i: int;
            while (i < 3)
                invariant bound: i <= 3;
                done_with i >= 3;
                decreasing 3 - i;
            {
                // loop body comment
                ghost send this, eGhostLog, i;
                i = i + 1;
            }
            counter = i;
            send this, ePing, counter;
        }

        on ePing do (v: int) {
            counter = v; // trailing statement comment
        }
    }
}

Theorem node_invariant {
    invariant nonneg: forall (n: Node) :: stateOf(n) == 0;
}
