//@ mode: check
//@ buffer: queue=bug(AssertionFailure), perSender=bug(AssertionFailure), bag=bug(AssertionFailure)
//@ expect-message: closed
//@ verify-replay: true
//@ verify-shrink: true

// Over a network that reorders, `eClose` can overtake the `eData` that was sent before it.

event eData: int;
event eClose;

machine Receiver [buffer = bag] {
    var closed: bool;

    start state S {
        on eData do (n: int) {
            assert !closed, "data after the connection was closed";
        }
        on eClose do {
            closed = true;
        }
    }
}

machine Main {
    start state S {
        entry {
            var r: machine;
            r = new Receiver();
            send r, eData, 1;
            send r, eClose;
        }
    }
}

test tc {
  system { Main, Receiver };
  main Main;
}
