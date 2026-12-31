//@ mode: compile-fail
//@ verify-lsp: true
// Each declaration with an error leaves the ones after it alone.

event ePing;

machine Node {
    start state Init {
        entry { send this, ePing; }
        ignore ePing;
    }
}

init ; //~ ERROR E0010: expected expression, found ';'
lemma { //~ ERROR E0010: expected identifier, found '{'
    invariant a: true;
}
theorem two {
    init true; //~ ERROR E0010: expected 'invariant', found identifier
    invariant b: 1 +; //~ ERROR E0010: expected expression, found ';'
    invariant c: true;
}
axiom state: 1 > 0; //~ ERROR E0010: reserved keyword 'state' cannot be used as an identifier
proof {
    prove ; //~ ERROR E0010: expected expression, found ';'
    prove two using ; //~ ERROR E0010: expected expression, found ';'
    prove two;
}
invariant last: forall (e: ePing) :: e sentBy; //~ ERROR E0010: expected expression, found ';'
invariant order: forall (e: ePing) :: e before; //~ ERROR E0010: expected expression, found ';'
invariant fine: true;

test tc {
    system { Node };
    main Node;
}
