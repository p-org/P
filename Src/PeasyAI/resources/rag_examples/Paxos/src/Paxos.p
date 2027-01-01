// Single-decree Paxos: several proposers try to agree on one value, with the help of acceptors.
// Nobody waits for all answers: a majority is enough, so some acceptors may be slow or silent.

// A ballot is one attempt to agree on a value. Every proposer has a ballot of its own.
type tVote = (ballot: int, value: int);

event ePrepare: (from: Proposer, ballot: int);
event ePromise: (from: Acceptor, vote: option[tVote]);
event eAccept: tVote;
event eAccepted: (from: Acceptor, vote: tVote);

machine Acceptor(learners: set[Learner]) {
    // It takes part in no ballot below this one.
    var promised: int = 0;
    var last: option[tVote] = none;

    on ePrepare do (request) {
        if (request.ballot > promised) {
            promised = request.ballot;
            send request.from, ePromise, (from = this, vote = last);
        }
    }

    on eAccept do (vote) {
        if (vote.ballot >= promised) {
            promised = vote.ballot;
            last = vote;
            send all learners, eAccepted, (from = this, vote = vote);
        }
    }
}

machine Proposer(acceptors: set[Acceptor], majority: int, ballot: int, wish: int) {
    var promises: set[Acceptor];
    // The newest vote that the acceptors told it about.
    var newest: option[tVote] = none;

    start state Preparing {
        entry {
            send all acceptors, ePrepare, (from = this, ballot = ballot);
        }

        on ePromise do (promise) {
            promises.add(promise.from);
            if (var vote = promise.vote) {
                if (vote.ballot > newest.getOr((ballot = 0, value = 0)).ballot) {
                    newest = vote;
                }
            }
            if (promises.size() >= majority) {
                goto Accepting;
            }
        }
    }

    state Accepting {
        entry {
            // Another value may be chosen already. Then the newest vote is for that value, so this
            // proposer has to propose it too.
            var value = newest.getOr((ballot = 0, value = wish)).value;
            send all acceptors, eAccept, (ballot = ballot, value = value);
        }
        // Answers after the majority.
        ignore ePromise;
    }
}

// A value is chosen once a majority has accepted it in the same ballot.
machine Learner(majority: int) {
    var votes: map[int, set[Acceptor]];
    var chosen: option[int] = none;

    on eAccepted do (accepted) {
        var ballot = accepted.vote.ballot;
        var voters = votes.get(ballot, {});
        voters.add(accepted.from);
        votes[ballot] = voters;
        if (voters.size() >= majority) {
            chosen = accepted.vote.value;
        }
    }
}
