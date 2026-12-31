//@ mode: check
//@ flags: --invariants
//@ engines: bugfinding, pex, pex+dpor, pex+ample, pex+symmetry, pex+scalarset, pex+bfs, pex+iddfs, pex+exact
//@ buffer: queue=pass, perSender=pass, bag=pass
//@ expect-property: invariant one_vote_each: held
//@ expect-property: invariant counted: held
//@ expect-property: reachable both: reached
//@ expect-property: reachable late: reached
// Votes carry nothing, so only `sentBy` tells who voted. Two equal messages of different senders
// stay two messages, also after the target took them.

event eVote;
event eAsk: Counter;

machine Voter {
    var voted: bool;

    start state Init {
        on eAsk do (counter) {
            if ($) {
                voted = true;
                send counter, eVote;
            }
        }
    }
}

machine Counter {
    var votes: int;

    start state Init {
        on eVote do {
            votes += 1;
        }
    }
}

machine Driver {
    start state Init {
        entry {
            var counter = new Counter();
            var voters = {new Voter(), new Voter()};
            send all voters, eAsk, counter;
        }
    }
}

invariant one_vote_each: forall (a: eVote, b: eVote, v: Voter) :: a sentBy v && b sentBy v ==> a == b;
invariant counted: forall (v: Voter) :: v.voted == exists (e: eVote) :: sent e && e sentBy v;
reachable both: exists (a: Voter, b: Voter, x: eVote, y: eVote) :: a != b && received(x) && received(y) && x sentBy a && y sentBy b;
reachable late: exists (v: Voter, a: eAsk, e: eVote) :: v.voted && a targets v && a before e && !(e sentBy v);

test tc {
    system { Driver, Voter, Counter };
    main Driver;
}
