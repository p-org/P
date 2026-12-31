//@ mode: check
//@ flags: --invariants
//@ engines: bugfinding, pex, pex+bfs, pex+exact
//@ expect: bug(InvariantViolation)
//@ expect-message: name = "b", age = 7

// The report shows the entry that breaks the invariant, and what the query goes through.

event eGo;

machine Main {
    var ages: map[string, int];

    entry {
        send this, eGo;
    }
    on eGo do {
        ages = {"a": 70, "b": 7, "c": 71};
    }
}

invariant adults: forall (m: Main) :: forall (name, age in m.ages) :: age >= 18;

test tc {
    system { Main };
    main Main;
}
