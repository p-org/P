//@ verify: pass
//@ check: pass
// At the start of a proof, a variable that holds a machine is empty or holds a machine that
// exists, also when the 'init-condition' is about something else.
event ePing: int;

machine Sink {
    ignore ePing;
}

machine Main {
    var limit: int;
    var out: Sink;
    var any_: machine;

    start state S {
        entry {
            out = new Sink();
            any_ = out;
            send out, ePing, limit;
        }
        ignore ePing;
    }
}

init-condition forall (m: Main) :: m.limit == 0;

invariant limits: forall (m: Main) :: m.limit == 0;
invariant pings: forall (e: ePing) :: unsent e || sent e ==> e.payload == 0;

test tc {
    system { Main, Sink };
    main Main;
}
