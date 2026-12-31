//@ mode: compile-fail
//@ verify-lsp: true

event eGo;

machine Mixed {
    on eGo do {} //~ ERROR E0010: 'Mixed' has states, so every handler belongs to one: move this into a state

    start state S {
        ignore eGo;
    }
}

spec AlsoMixed observes eGo {
    hot state Waiting {
        on eGo goto Waiting;
    }

    entry {} //~ ERROR E0010: 'AlsoMixed' has states, so every handler belongs to one: move this into a state
}

scenario Seen observes eGo {
    on eGo do {} //~ ERROR E0010: a scenario needs states, because it is covered when it ends in a `cold` state
}

machine Acts {
    on eGo do {}
    action go {} //~ ERROR E0010: an action belongs to a state
}

machine Typo {
    on eGo {} //~ ERROR E0010: expected 'do' or 'goto'
    handle eGo {} //~ ERROR E0010: expected 'var', 'fun', 'state', or a handler such as 'on' inside machine body, found identifier
}

// The only state has no name.
machine Again {
    on eGo do {
        goto start; //~ ERROR E0010: reserved keyword 'start'
    }
}

machine Main {
    entry {}
}
