//@ mode: compile-fail
//@ verify-lsp: true
// Only specifications can ask about messages.

event ePing: int;

machine Node {
    var other: Node;
    var kind: event;

    start state Init {
        entry {
            other = this;
            kind = ePing;
            send other, ePing, 1;
            if (kind sentBy other) { //~ ERROR E0451: 'sentBy' is only allowed in verification specifications
                other = this;
            }
            if (kind targets other) { //~ ERROR E0451: 'targets' is only allowed in verification specifications
                other = this;
            }
            if (kind before kind) { //~ ERROR E0451: 'before' is only allowed in verification specifications
                other = this;
            }
        }
        on ePing do {
            assert forall (e: ePing) :: e sentBy other;
        }
    }
}

invariant sender: forall (e: ePing) :: e sentBy 3; //~ ERROR E0451: 'sentBy' needs a machine on its right, found 'int'
invariant message: forall (n: Node) :: n sentBy n; //~ ERROR E0451: 'sentBy' needs a message on its left, found 'Node'
invariant target: forall (e: ePing) :: e targets e; //~ ERROR E0451: 'targets' needs a machine on its right, found 'ePing'
invariant target_of: forall (n: Node) :: 3 targets n; //~ ERROR E0451: 'targets' needs a message on its left, found 'int'
invariant order: forall (e: ePing) :: e before 3; //~ ERROR E0451: 'before' compares two messages, found 'ePing' and 'int'

test tc {
    system { Node };
    main Node;
}
