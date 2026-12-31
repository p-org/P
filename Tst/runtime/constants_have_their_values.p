//@ mode: check
//@ expect: pass
//@ engines: bugfinding, pex, pex+dpor, pex+symmetry, observe

const NODES = 3;
const QUORUM = NODES / 2 + 1;
const REST = -7 % 3;
const PART = -7 / 2;
const LARGE = 2147483647 * 4;
const PRIMES: set[int] = {2, 3, 5, 3};
const COUNT = PRIMES.size() + sizeof(NAMES);
const NAMES = {1: "one", 2: "two"};
const SAME: event = eVote;
const PAIR = (low = -1, high = NODES);

event eVote: int;
event eDone;

spec Counts(quorum: int) observes eVote, eDone {
    var votes: int;
    var needed: int = QUORUM;
    on eVote do (n) {
        assert n < NODES;
        votes += 1;
    }
    on eDone do {
        assert votes >= needed && quorum == needed;
    }
}

machine Voter(leader: machine, id: int) {
    entry {
        send leader, SAME, id;
    }
}

machine Leader {
    var votes: int;
    var top: int = NODES * 2;
    entry {
        assert QUORUM == 2 && COUNT == 5 && top == 6 && PAIR.low == -1 && PAIR.high == 3;
        // The same as for the variables.
        var seven = -7;
        assert REST == seven % 3 && PART == seven / 2, format("{0} {1}", REST, PART);
        var big = 2147483647;
        assert LARGE == big * 4;
        assert NAMES[2] == "two" && 5 in PRIMES && 4 !in PRIMES;
        for (id in 0 ..< NODES) {
            new Voter(this, id);
        }
    }
    on eVote do {
        votes += 1;
        if (votes == QUORUM) {
            announce eDone;
        }
    }
}

test tcConstants {
    system { Leader, Voter };
    main Leader;
    check Counts(QUORUM);
}
