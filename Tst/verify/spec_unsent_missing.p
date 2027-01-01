//@ verify: fail
//@ check: pass
// `running` is false while the stop of the only `Main` waits. The property is true between
// handlers, but a proof needs what `spec_unsent.p` says with `unsent`.
event eGo; event eStart; event eStop;

machine Sink { start state S { ignore eGo, eStart, eStop; } }
machine Main {
    var s: machine;
    start state Init {
        entry { s = new Sink(); send this, eGo; } 
        ignore eStart, eStop;
        on eGo do {
            send s, eStart;
            send s, eStop;
            goto Done;
        }
    }
    state Done { ignore eGo, eStart, eStop; }
}
spec W observes eStart, eStop { var running: bool; start state S {
    on eStart do { running = true; }
    on eStop do { running = false; } } }

init forall (m: Main, n: Main) :: m == n;
invariant one: forall (m: Main, n: Main) :: m == n;
invariant ready: forall (m: Main, e: eGo) :: sent e ==> m.s != default(machine);
invariant stopped: !W.running;

test tc {
  system { Main, Sink };
  main Main;
  check W;
}
