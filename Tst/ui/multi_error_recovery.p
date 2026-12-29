//@ mode: compile-fail
//@ flags: --collecting
//@ verify-lsp: true

event ePing: int;

machine MultiErr {
    var count: int;

    start state Init {
        on eMissing do { //~ ERROR E0103: undefined event
            count = true; //~ ERROR E0201
            ghostCount = 1; //~ ERROR E0102: undefined variable
        }
    }
}
