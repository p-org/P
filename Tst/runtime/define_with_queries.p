//@ mode: check
//@ flags: --invariants
//@ engines: bugfinding, pex, pex+dpor, pex+ample, pex+symmetry, pex+scalarset, pex+bfs, pex+iddfs, pex+exact
//@ expect: pass
//@ expect-property: axiom quorums_overlap: held
//@ expect-property: invariant enough: held
// Queries in definitions, some of them over values of the driver.
event eVote: Voter;

pure isQuorum(s: set[Voter]): bool;
pure others(v: Voter): set[Voter];
pure voters(): set[Voter];

axiom quorums_overlap: exists (v: Voter) :: v in voters() && isQuorum(voters());

machine Voter {
    start state Init {}
}

machine Counter {
    var votes: set[Voter];
    var done: bool;

    start state Init {
        on eVote do (v: Voter) {
            assert v !in others(v) && others(v).size() == 2;
            votes += (v);
            done = isQuorum(votes);
        }
    }
}

machine Driver {
    start state Init {
        entry {
            var all_voters: set[Voter] = {new Voter(), new Voter(), new Voter()};
            define voters() = all_voters;
            define others(v) = {x for x in all_voters if x != v};
            define isQuorum(s) = (forall (x in s) :: x in all_voters) && 2 * {x for x in all_voters if x in s}.size() > all_voters.size();
            var counter = new Counter();
            for (v in all_voters) {
                send counter, eVote, v;
            }
        }
    }
}

invariant enough: forall (c: Counter) :: c.done == c.votes.size() >= 2;

test tc {
    system { Driver, Voter, Counter };
    main Driver;
}
