//@ mode: check
//@ expect: bug(NullTarget)

event ePing;

machine Target {
    start state Ready {
        on ePing do {}
    }
}

machine Main {
    start state Boot {
        entry {
            var t: Target;
            send t, ePing;
        }
    }
}

test tcNullTargetExact {
  system { Main, Target };
  main Main;
}
