//@ mode: check
//@ flags: --invariants
//@ engines: bugfinding, pex, pex+dpor, pex+ample, pex+symmetry, pex+scalarset, pex+bfs, pex+iddfs, pex+exact
//@ expect: pass
//@ expect-property: axiom quorums_meet: held
//@ expect-property: init-condition 1: held
//@ expect-property: invariant seen_vote: held
//@ expect-property: invariant done_enough: held
//@ expect-property: invariant ranked: held
//@ expect-property: reachable two: reached
//@ expect-property: reachable not_two: reached
//@ expect-property: reachable best_first: reached
// Invariants, axioms and `reachable` use what the test and its driver define. The driver has two
// definitions of `isQuorum`, and each run uses one of them.
event eVote: Voter;
event eAsk: Counter;
pure voters(): set[Voter];
pure isQuorum(s: set[Voter]): bool;
pure rank(v: Voter): int;
pure best(): Voter;
const enough: int;
axiom quorums_meet: forall (a: Counter) :: isQuorum(a.seen) ==> a.seen.size() >= enough;
init-condition forall (v: Voter) :: v in voters();

machine Voter {
    start state Init {
        on eAsk do (c: Counter) {
            send c, eVote, this;
        }
    }
}

machine Counter {
    var seen: set[Voter];
    var done: bool;

    start state Init {
        on eVote do (v: Voter) {
            seen += (v);
            done = isQuorum(seen);
        }
    }
}

machine Driver {
    start state Init {
        entry {
            var all_voters: set[Voter];
            for (i in 0 ..< 3) {
                all_voters += (new Voter());
            }
            var last: Voter;
            for (v in all_voters) {
                last = v;
            }
            define voters() = all_voters;
            define best() = last;
            define rank(v) = if (v == last) 1 else 0;
            if ($) {
                define isQuorum(s) = 2 * s.size() > all_voters.size();
            } else {
                define isQuorum(s) = s == all_voters;
            }
            var c = new Counter();
            for (v in all_voters) {
                send v, eAsk, c;
            }
        }
    }
}

invariant seen_vote: forall (c: Counter, v: Voter) :: v in c.seen ==> v in voters();
invariant done_enough: forall (c: Counter) :: c.done ==> c.seen.size() >= enough;
invariant ranked: forall (v: Voter) :: v == best() == (rank(v) == 1);
reachable two: exists (c: Counter) :: c.done && c.seen.size() == 2;
reachable not_two: exists (c: Counter) :: !c.done && c.seen.size() == 2;
reachable best_first: exists (c: Counter) :: c.seen == {best()};

test tc {
    system { Driver, Voter, Counter };
    main Driver;
    define enough = 2;
}
