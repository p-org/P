//@ mode: conformance
//@ expect: pass
//@ engines: pex, rust-emit

enum Mode {
    INC,
    DEC
}

event eStep: int;
event eSetMode: Mode;
event eReset;
event eNoop;
event eAudit: int;

machine Counter {
    var total: int;
    var steps: int;
    var mode: Mode;

    start state Ready {
        entry {
            total = 0;
            steps = 0;
            mode = INC;
        }

        ignore eNoop;
        defer eReset;

        on eSetMode do (m: Mode) {
            mode = m;
            goto Active;
        }

        on eStep do (delta: int) {
            total = total + delta;
            steps = steps + 1;
            announce eAudit, total;
            goto Active;
        }
    }

    state Active {
        ignore eNoop;

        on eSetMode do (m: Mode) {
            mode = m;
        }

        on eStep do (delta: int) {
            if (mode == INC) {
                total = total + delta;
            } else {
                total = total - delta;
            }
            steps = steps + 1;
            assert steps <= 10, "step bound exceeded";
            announce eAudit, total;
        }

        on eReset goto Ready with {
            total = 0;
        }
    }
}

machine Main {
    start state Drive {
        entry {
            var c: Counter;
            c = new Counter();
            send c, eNoop;
            send c, eStep, 5;
            send c, eStep, 3;
            send c, eSetMode, DEC;
            send c, eStep, 2;
            send c, eReset;
            send c, eStep, 4;
        }
    }
}

test tcLockstepCounter {
  system { Main, Counter };
  main Main;
}
