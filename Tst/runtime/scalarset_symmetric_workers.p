//@ mode: check
//@ expect: pass
//@ engines: pex, pex+scalarset, pex+exact

event eWork: Worker;
event eAck;
event eDone: Worker;

machine Coordinator {
    var acked: int;
    var completed: int;

    start state Running {
        on eWork do (w: Worker) {
            acked = acked + 1;
            send w, eAck;
        }

        on eDone do (w: Worker) {
            completed = completed + 1;
            assert completed <= 3, "completed exceeded worker pool size";
        }
    }
}

machine Worker {
    var coord: Coordinator;

    start state Init {
        entry (c: Coordinator) {
            coord = c;
            send coord, eWork, this;
            goto WaitingAck;
        }
    }

    state WaitingAck {
        on eAck do {
            send coord, eDone, this;
            goto Finished;
        }
    }

    state Finished {}
}

machine Main {
    start state Boot {
        entry {
            var c: Coordinator;
            c = new Coordinator();
            new Worker(c);
            new Worker(c);
            new Worker(c);
        }
    }
}

test tcScalarsetWorkers [main=Main]: { Main, Coordinator, Worker };
