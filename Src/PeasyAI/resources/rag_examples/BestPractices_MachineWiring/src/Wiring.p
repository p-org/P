// How machines get to know each other, from the simplest way to the one that is rarely needed.

// 1. A parameter: `Coordinator` gets its workers when it is created, so they are created before it.
// 2. A message: the workers don't need to know the coordinator. Each request says whom to answer.

event eJob: (from: Coordinator, item: int);
event eResult: int;

machine Worker {
    on eJob do (job) {
        send job.from, eResult, job.item * 2;
    }
}

machine Coordinator(workers: set[Worker], item: int) {
    var results: seq[int];

    start state Waiting {
        entry {
            send all workers, eJob, (from = this, item = item);
        }
        on eResult do (result) {
            results.append(result);
            if (results.size() == workers.size()) {
                goto Finished;
            }
        }
    }

    state Finished {}
}

// 3. A setup event, for machines that know each other in a circle: no order of creation would do.
//    Use an event that means nothing else, and defer the other events until it is there, because
//    they can come first.

event eNext: Node;
// The number of nodes that had the token.
event eToken: int;

machine Node {
    start state Unconnected {
        on eNext goto Connected;
        defer eToken;
    }

    state Connected {
        entry (node: Node) {
            next = node;
        }
        on eToken do (count) {
            seen = count;
            if (count < 10) {
                send next, eToken, count + 1;
            }
        }
    }

    var next: Node;
    var seen: int = 0;
}
