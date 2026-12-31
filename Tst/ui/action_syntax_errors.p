//@ mode: compile-fail
//@ verify-lsp: true

event eGo;

// Each mistake gives one error, and the rest of the machine is read as usual.

machine NoName {
    start state S {
        action { goto S; } //~ ERROR E0010: an action needs a name
    }
}

machine Parameters {
    start state S {
        action retry (n: int) { goto S; } //~ ERROR E0010: an action has no parameters
    }
}

machine FairHandler {
    start state S {
        fair on eGo do {} //~ ERROR E0010: `fair` belongs before `action`
    }
}

machine Outside {
    action retry { } //~ ERROR E0010: an action belongs to a state
    start state S {}
}

machine FairName {
    start state S {
        fair retry { goto S; } //~ ERROR E0010: `fair` belongs before `action`
    }
}

machine BadCondition {
    start state S {
        action retry when { goto S; } //~ ERROR E0010: expected a condition after `when`, found '{'
        action empty when {} //~ ERROR E0010: expected a condition after `when`, found '{'
        action wait when (1 < ) { goto S; } //~ ERROR E0010: expected expression
        on eGo goto S;
    }
}

machine NoBody {
    start state S {
        action retry; //~ ERROR E0010: expected '{'
        action wait goto S; //~ ERROR E0010: expected '{'
    }
}

machine Main {
    start state S {}
}
