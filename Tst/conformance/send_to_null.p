//@ mode: conformance
//@ expect: bug(NullTarget)
//@ engines: pex, rust-emit

// Sending to 'null' is an error. The payload is evaluated before it is found out.

event eGo: int;
event eNote: int;

machine Sender {
    var target: machine;

    start state Ready {
        on eGo do (n: int) {
            send target, eNote, Bump(n);
        }
        ignore eNote;
    }

    fun Bump(n: int): int {
        send this, eNote, n;
        return n + 1;
    }
}

machine Main {
    start state S {
        entry { send new Sender(), eGo, 1; }
    }
}

test tcNull {
  system { Main, Sender };
  main Main;
}
