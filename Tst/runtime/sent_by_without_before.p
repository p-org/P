//@ mode: check
//@ flags: --invariants
//@ engines: bugfinding, pex, pex+dpor, pex+ample, pex+symmetry, pex+scalarset, pex+bfs, pex+iddfs, pex+exact
//@ buffer: queue=pass, perSender=pass, bag=pass
//@ expect-property: invariant in_some_place: held
//@ expect-property: invariant only_own: held
//@ expect-property: invariant asks_nothing: held
//@ expect-property: reachable waits: reached
//@ expect-property: reachable taken: reached
// No property uses `before`, so the messages are read from the buffers and from the set of those
// that were taken. Both know the sender, and equal messages of two senders are two.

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
            send new Voter(), eAsk, counter;
            send new Voter(), eAsk, counter;
        }
    }
}

invariant in_some_place: forall (v: Voter) :: v.voted ==> exists (e: eVote) :: (inflight e || received(e)) && e sentBy v;
invariant only_own: forall (e: eVote, v: Voter) :: e sentBy v ==> v.voted;
invariant asks_nothing: forall (e: eVote, c: Counter) :: received(e) ==> c.votes > 0;
reachable waits: exists (v: Voter, e: eVote) :: inflight e && e sentBy v;
// This one comes last and does not ask who sent it.
reachable taken: exists (e: eVote) :: received(e);

test tc {
    system { Driver, Voter, Counter };
    main Driver;
}
