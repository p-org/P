//@ mode: compile-fail
//@ verify-lsp: true

event ePing: int;

machine TypoDemo {
    var count: int;

    start state Init {
        on ePign do { //~ ERROR E0103: undefined event
            //~ HELP did you mean 'ePing'
            coutn = 1; //~ ERROR E0102: undefined variable
            //~ HELP did you mean 'count'
        }
    }
}
