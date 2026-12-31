// Lets machines fail: `new FailureInjector(nodes, 1)` halts at most one of the `nodes`, at any time.
// The nodes need no code for this. A halted machine does nothing, and messages to it are lost.

// This node fails. It can still do a few steps until it gets the `halt`.
event eNodeFailed: machine;

machine FailureInjector(nodes: set[machine], failures: int) {
    var running: set[machine];
    var left: int;

    start state Injecting {
        entry {
            running = nodes;
            left = failures;
        }
        // Not fair: a run in which fewer nodes fail, or none, is possible too.
        action fail when left > 0 && running.size() > 0 {
            var node = choose(running);
            running -= node;
            left -= 1;
            announce eNodeFailed, node;
            send node, halt;
        }
    }
}
