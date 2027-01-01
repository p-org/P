//@ verify: pass
//@ check: pass
// Two observed events of one handler. `W` sees them one at a time, and other machines run in
// between, so the proof has to say what waits then.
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
    on eStart do { assert !running; running = true; }
    on eStop do { assert running; running = false; } } }

init forall (m: Main, n: Main) :: m == n;
invariant one: forall (m: Main, n: Main) :: m == n;
invariant ready: forall (m: Main, e: eGo) :: sent e ==> m.s != default(machine);
invariant started: forall (e: eStart, m: Main) :: sent e ==> m is Done;
invariant stopped: forall (e: eStop, m: Main) :: sent e ==> m is Done;
invariant done: forall (m: Main) :: W.running ==> m is Done;
invariant first: forall (e: eStart) :: !(unsent e);
invariant last: forall (a: eStop, b: eStop) :: sent a && sent b ==> a == b;
invariant running: forall (e: eStop) :: unsent e ==> W.running;

test tc {
  system { Main, Sink };
  main Main;
  check W;
}
