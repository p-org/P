//@ mode: compile-fail
//@ verify-lsp: true

event eGo;

spec Watch observes eGo {
    start state S {
        ignore eGo;

        action look {} //~ ERROR E0310: a spec has no actions
    }
}

machine Main {
    var n: int;

    start state S {
        action twice {}
        action twice {} //~ ERROR E0304: state 'S' has two actions named 'twice'

        action number when n {} //~ ERROR E0201: a `when` condition is a 'bool', but this has type 'int'
        action typo when m < 3 {} //~ ERROR E0102: undefined identifier 'm'

        // The body is an ordinary body.
        action body {
            n = true; //~ ERROR E0201
            goto Nowhere; //~ ERROR E0106: undefined target state 'Nowhere'
        }
    }

    state T {
        // The same name in another state is another action.
        action twice {}
    }
}
