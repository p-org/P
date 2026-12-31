//@ mode: conformance
//@ expect: bug(AssertionFailure)
//@ expect-message: key not found in map
//@ engines: bugfinding, pex, pex+exact, rust-emit, observe

// `p check`, `p observe` and the compiled monitor agree on queries in a spec, and all of them fail
// at the vote that is missing.

event eVote: (by: int, yes: bool);
event eClose: set[int];
event eLog: seq[int];

machine Main {
    entry {
        announce eVote, (by = 1, yes = true);
        announce eVote, (by = 2, yes = false);
        announce eVote, (by = 3, yes = true);
        announce eClose, {1, 2, 3};
        announce eLog, [1, 3, 3];
        announce eLog, [];
        announce eVote, (by = 7, yes = true);
        announce eClose, {2, 7, 1};
        announce eClose, {1, 7, 8};
        announce eLog, [9];
    }
}

spec Majority observes eVote, eClose, eLog {
    var votes: map[int, bool];
    var yes: set[int];

    on eVote do (v) {
        votes[v.by] = v.yes;
        assert forall (k, y in votes) :: y || k == 2;
    }
    on eClose do (members) {
        assert exists (k, y in votes) :: y && k in members;
        yes = {m for m in members if votes[m]};
        assert yes == {k for k, y in votes if y && k in members};
        assert yes.size() > members.size() / 2;
    }
    on eLog do (log) {
        var twice = [n * 2 for n in log if n > 1];
        assert forall (n in log) :: n in yes;
        assert forall (i in 0 ..< log.size(), j in 0 ..< i) :: log[j] <= log[i];
        assert twice == (if (log.size() == 0) [] else [6, 6]);
    }
}

test tcVotes {
    system { Main };
    main Main;
    check Majority;
}
