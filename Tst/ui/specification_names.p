//@ mode: compile-pass
//@ verify-fmt: true
//@ verify-lsp: true
// The names of declarations and operators of a specification. None of them is a reserved word.

event ePing: int;
event ePong: int;

machine Node {
    var next: Node;
    var count: int;
    // These are names like any other.
    var init: int;
    var before: int;
    var proof: bool;

    start state Init {
        entry {
            var lemma = 1;
            init = lemma;
            before = init - 1;
            theorem(before);
            next = this;
            send next, ePing, sentBy();
        }
        on ePing do (theorem) {
            count = theorem;
            proof = init == before;
            goto Done;
        }
    }

    state Done {
        ignore ePing, ePong;
    }

    fun theorem(sentBy: int) {
        count = sentBy;
        init = 3;
        before = 4;
    }

    fun sentBy(): int {
        return before;
    }
}

// Does it hold at the start?
pure owner(e: ePing): Node;

init forall (n: Node) :: n.count == 0;
init /* a comment */ true;
init (forall (n: Node) :: n.next == n) || true;

axiom one: 1 > 0;

invariant alone: forall (n: Node) :: n.count >= 0 || n is Done;

lemma messages {
    invariant from_node: forall (e: ePing) :: sent e ==> exists (n: Node) :: e sentBy n;
    invariant ordered: forall (a: ePing, b: ePong) :: sent a && sent b ==> a before b || b before a;
}

theorem /* named */ main_theorem {
    invariant to_next: forall (e: ePing, n: Node) :: e sentBy n && !(e targets n.next) ==> !(n is Init);
    invariant both: forall (a: ePing, b: ePing) :: a before b && !(a sentBy /* who */ owner(b)) ==> !(b before /* why */ a);
}

proof first {
    prove messages;
}

proof {
    prove main_theorem using messages;
    prove default;
}

test tc {
    system { Node };
    main Node;
}
