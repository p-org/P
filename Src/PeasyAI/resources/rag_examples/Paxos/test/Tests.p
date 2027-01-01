machine Driver(acceptors: int, majority: int, proposers: int) {
    entry {
        var learners = {new Learner(majority), new Learner(majority)};
        var all_acceptors: set[Acceptor] = {};
        for (i in 0 ..< acceptors) {
            all_acceptors.add(new Acceptor(learners));
        }
        for (i in 0 ..< proposers) {
            new Proposer(acceptors = all_acceptors, majority = majority, ballot = i + 1, wish = 100 + i);
        }
    }
}

module Paxos = { Acceptor, Proposer, Learner };

invariant agreement: forall (a: Learner, b: Learner) :: a.chosen == none || b.chosen == none || a.chosen == b.chosen;

test tcPaxos(acceptors: int in [3, 5], proposers: int in [1, 2]) {
    system Paxos;
    main Driver(acceptors, acceptors / 2 + 1, proposers);
    reachable chosen: exists (l: Learner) :: l.chosen != none;
}

// Why it has to be a majority: two quorums without a common acceptor can choose different values.
test tcQuorumTooSmall {
    system Paxos;
    main Driver(acceptors = 3, majority = 1, proposers = 2);
    expect violation agreement;
}
