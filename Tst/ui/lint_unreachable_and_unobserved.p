//@ mode: lint
//@ verify-lsp: true

event ePing;
event eUnused;

machine Main {
    start state Active {
        entry {
            send this, ePing;
        }

        on ePing do {
            goto Active;
            send this, ePing; //~ WARN L0103
        }

        on eUnused do {} //~ WARN L0103
    }

    state DeadState {} //~ WARN L0101
}

scenario BadScenario observes ePing {
    start cold state TriviallyDone { //~ WARN L0102
        on ePing goto Done;
    }

    cold state Done {}
}
