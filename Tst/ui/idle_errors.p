//@ mode: compile-fail

// `on idle` is a handler of a machine for the moment when it can handle no message. It is no event.

event eA;
event eB: int;

machine M {
    start state S {
        entry { }
        defer idle; //~ ERROR E0305: cannot defer 'idle' event
        ignore eA, idle; //~ ERROR E0305: cannot ignore 'idle' event
        on idle, eB do (n) { } //~ ERROR E0305: 'idle' has no payload
    }

    state T {
        on idle do { }
        on idle goto S; //~ ERROR E0304: duplicate handler for event 'idle' in state 'T'
    }

    state U {
        on idle do (n: int) { } //~ ERROR E0201: type mismatch: handler expects 'int', but event payload has type 'null'
        on eA do {
            send this, idle; //~ ERROR E0102: undefined identifier 'idle'
            raise idle; //~ ERROR E0102: undefined identifier 'idle'
            receive {
                case eB (n: int) { }
                case idle { }
                case idle { } //~ ERROR E0304: duplicate event 'idle' in receive statement
            }
        }
    }
}

spec Watch observes eA, idle { //~ ERROR E0103: 'idle' is no event; it can only stand after 'on' and 'case'
    start state S {
        on idle do { } //~ ERROR E0310: spec/scenario monitor cannot handle 'idle', 'null' or 'halt' event
        on idle goto S; //~ ERROR E0310: spec/scenario monitor cannot handle 'idle', 'null' or 'halt' event
        ignore idle; //~ ERROR E0305: cannot ignore 'idle' event
    }
}
