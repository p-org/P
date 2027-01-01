//@ mode: check
//@ expect: bug(AssertionFailure)
//@ expect-message: the payload is 1000
//@ engines: bugfinding, pex, pex+dpor

// A spec raises an event with a payload. The handler ends at the `raise`, also when a function
// raises. The spec does not observe eLocal, because no machine sends it.

event eStart;
event eLocal: int;

machine Main {
    start state Init {
        entry {
            announce eStart;
        }
    }
}

spec Raises observes eStart {
    start state Init {
        on eStart do {
            raiseLocal();
            assert false, "code after raise ran";
        }
        on eLocal do (payload: int) {
            assert payload != 1000, f"the payload is {payload}";
        }
    }
    fun raiseLocal() {
        raise eLocal, 1000;
    }
}

test tcRaise {
  system { Main };
  main Main;
  check Raises;
}
