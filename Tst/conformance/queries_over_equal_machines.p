//@ mode: conformance
//@ expect: pass
//@ engines: bugfinding, pex, pex+dpor, pex+ample, pex+symmetry, pex+scalarset, pex+bfs, pex+iddfs, pex+exact

// A query treats all elements alike, so it cannot tell equal machines apart. The searches that use
// this give the same result as those that do not.

event eAsk: Main;
event eVote: (who: Voter, yes: bool);

machine Voter {
    on eAsk do (m) {
        send m, eVote, (who = this, yes = $);
    }
}

machine Main {
    var voters: set[Voter];
    var votes: map[Voter, bool];

    start state Voting {
        entry {
            for (i in 0 ..< 3) {
                voters += (new Voter());
            }
            send all voters, eAsk, this;
        }
        on eVote do (v) {
            var yes: set[Voter];
            votes[v.who] = v.yes;
            yes = {w for w, y in votes if y};
            assert forall (w in yes) :: w in voters && votes[w];
            assert (exists (w in voters) :: w !in votes) == votes.size() < 3;
            assert {w for w in voters if votes.get(w, false)} == yes;
            assert forall (a in yes, b in voters.difference(yes)) :: a != b;
            if (2 * yes.size() > voters.size()) {
                goto Decided;
            }
        }
    }

    state Decided {
        ignore eVote;
    }
}

test tcVotes {
    system { Main, Voter };
    main Main;
}
