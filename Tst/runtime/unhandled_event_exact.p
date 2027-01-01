//@ mode: check
//@ expect: bug(UnhandledEvent)
//@ expect-machine: Worker

event eStart;
event eSurprise: int;

machine Worker {
    start state Idle {
        on eStart do {}
    }
}

machine Main {
    start state Boot {
        entry {
            var w: machine;
            w = new Worker();
            send w, eStart;
            send w, eSurprise, 99;
        }
    }
}

test tcUnhandledExact {
  system { Main, Worker };
  main Main;
}
