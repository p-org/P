// Two-phase commit with a timeout: a transaction commits at all participants or at none.

import std.{Timer, StartTimer, CancelTimer, eTimeOut};

event eRequest: Client;
event eReply: (committed: bool);
event ePrepare: (from: Coordinator, tx: int);
event eVote: (from: Participant, tx: int, yes: bool);
event eDecision: (tx: int, commit: bool);

machine Coordinator(participants: set[Participant]) {
    var timer: Timer;
    var tx: int = 0;
    var votes: set[Participant];
    var client: option[Client] = none;

    start state Init {
        entry {
            timer = new Timer(this);
            goto Idle;
        }
    }

    state Idle {
        on eRequest do (from) {
            tx += 1;
            votes = {};
            client = from;
            send all participants, ePrepare, (from = this, tx = tx);
            StartTimer(timer);
            goto Voting;
        }
        // They belong to a transaction that is over.
        ignore eVote, eTimeOut;
    }

    state Voting {
        defer eRequest;

        on eVote do (vote) {
            if (vote.tx != tx) {
                return;
            }
            if (!vote.yes) {
                Decide(false);
            }
            votes.add(vote.from);
            if (votes.size() == participants.size()) {
                Decide(true);
            }
        }

        // It can be the timeout of an earlier transaction, which is no harm: to abort is always
        // allowed.
        on eTimeOut do {
            Decide(false);
        }
    }

    fun Decide(commit: bool) {
        CancelTimer(timer);
        send all participants, eDecision, (tx = tx, commit = commit);
        if (var c = client) {
            send c, eReply, (committed = commit);
        }
        goto Idle;
    }
}

machine Participant {
    var agreed: set[int];
    var committed: set[int];
    var aborted: set[int];

    on ePrepare do (request) {
        // Now and then it is too slow, or broken. That is what the timeout is for.
        if (choose(9) == 0) {
            return;
        }
        var yes = choose();
        if (yes) {
            agreed.add(request.tx);
        }
        send request.from, eVote, (from = this, tx = request.tx, yes = yes);
    }

    on eDecision do (decision) {
        if (decision.commit) {
            committed.add(decision.tx);
        } else {
            aborted.add(decision.tx);
        }
    }
}

// Sends its requests one after the other.
machine Client(coordinator: Coordinator, requests: int) {
    var left: int;

    start state Init {
        entry {
            left = requests;
            goto Asking;
        }
    }

    state Asking {
        entry {
            if (left == 0) {
                goto Done;
            }
            left -= 1;
            send coordinator, eRequest, this;
        }
        on eReply goto Asking;
    }

    state Done {}
}
