//@ mode: compile-fail
//@ verify-lsp: true
// Two machines can have a state of the same name, so `is State` needs to know which one is meant.

event eGo;

// It has a state of the same name, but no variable of type `machine` holds a spec.
spec Servers observes eGo {
    start state Busy {
        ignore eGo;
    }

    state Watching {}
}

machine Client {
    start state Idle {
        entry {
            send this, eGo;
        }
        on eGo goto Busy;
    }

    state Busy {}
}

machine Server {
    start state Busy {}

    state Watching {}
}

machine Main {
    start state S {
        entry {
            new Client();
            new Server();
        }
    }
}

invariant kind: forall (m: machine) :: m is Client || m is Server || m is Main;
invariant known: forall (c: Client, s: Server) :: s is Busy && (c is Idle || c is Busy);
invariant both: forall (c: Client) :: c is Idle ==> !(c is Busy);

invariant some: forall (m: machine) :: m is Busy; //~ ERROR E0451: a value of type 'machine' cannot be 'Busy'
//~ HELP it is a state of 'Client'; a variable of type 'Client' can be asked for it
invariant typo: forall (m: machine) :: m is Sever; //~ ERROR E0451: a value of type 'machine' cannot be 'Sever'
//~ HELP did you mean 'Server'?
invariant of_spec: forall (m: machine) :: m is Watching; //~ ERROR E0451: a value of type 'machine' cannot be 'Watching'
//~ HELP it is a state of 'Server'; a variable
invariant other: forall (s: Server) :: s is Idle; //~ ERROR E0451: unknown state or machine 'Idle' for 'Server'

test tc {
    system { Main, Client, Server };
    main Main;
}
