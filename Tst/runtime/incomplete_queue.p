//@ mode: check
//@ buffer: queue=incomplete(queue), perSender=incomplete(queue), bag=incomplete(queue)
//@ engines: pex, pex+dpor, pex+ample, pex+symmetry, pex+scalarset, pex+bfs, pex+iddfs, pex+exact
//@ max-queue-size: 2

// The bug needs three waiting messages, because the worker takes none before eOpen. With a bound of
// two every run is cut, which is neither a bug nor a pass.

event eJob;
event eOpen;

machine Worker {
    var done: int;

    start state Closed {
        defer eJob;
        on eOpen goto Working;
    }

    state Working {
        on eJob do {
            done = done + 1;
            assert done < 3, "third job";
        }
    }
}

machine Main {
    start state Init {
        entry {
            var w: Worker;
            w = new Worker();
            send w, eJob;
            send w, eJob;
            send w, eJob;
            send w, eOpen;
        }
    }
}

test tcQueue {
  system { Main, Worker };
  main Main;
}
