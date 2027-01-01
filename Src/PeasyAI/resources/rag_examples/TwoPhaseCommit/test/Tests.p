invariant atomic: forall (a: Participant, b: Participant) :: forall (tx in a.committed) :: tx !in b.aborted;

// Nothing commits against the vote of a participant.
invariant agreed: forall (a: Participant, b: Participant) :: forall (tx in a.committed) :: tx in b.agreed;

// Every request gets an answer.
spec Progress observes eRequest, eReply {
    var open: int = 0;

    start cold state Idle {
        on eRequest do {
            open = 1;
            goto Waiting;
        }
    }

    hot state Waiting {
        on eRequest do {
            open += 1;
        }
        on eReply do {
            open -= 1;
            if (open == 0) {
                goto Idle;
            }
        }
    }
}

machine Driver(participants: int, clients: int) {
    entry {
        var all_participants: set[Participant] = {};
        for (i in 0 ..< participants) {
            all_participants.add(new Participant());
        }
        var coordinator = new Coordinator(all_participants);
        for (i in 0 ..< clients) {
            new Client(coordinator = coordinator, requests = 2);
        }
    }
}

test tcTwoPhaseCommit(clients: int in [1, 2]) {
    system { Coordinator, Participant, Client, std.Timer };
    main Driver(participants = 2, clients = clients);
    check Progress;
    reachable committed: exists (p: Participant) :: p.committed.size() > 0;
    reachable aborted: exists (p: Participant) :: p.aborted.size() > 0;
}
