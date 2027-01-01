//@ mode: conformance
//@ expect: pass
//@ engines: pex, rust-emit, observe

event eAcquire: int;
event eUse: int;
event eRelease: int;

spec LockProtocol observes eAcquire, eUse, eRelease {
    var owner: int;
    var uses: int;

    start state Free {
        on eAcquire goto Held with (id: int) {
            owner = id;
            uses = 0;
        }
    }

    hot state Held {
        on eUse do (id: int) {
            assert id == owner, "non-owner used lock";
            uses = uses + 1;
            assert uses <= 3, "lock held for too many operations";
        }

        on eRelease do (id: int) {
            assert id == owner, "non-owner released lock";
            goto Free;
        }
    }
}

machine Main {
    start state Drive {
        entry {
            announce eAcquire, 1;
            announce eUse, 1;
            announce eUse, 1;
            announce eRelease, 1;
            announce eAcquire, 2;
            announce eUse, 2;
            announce eRelease, 2;
        }
    }
}

test tcLockstepMonitor {
  system { Main };
  main Main;
  check LockProtocol;
}
