// A driver is an ordinary machine. Its parameters say how large the system is, so one driver is
// enough for several tests.

machine WorkersDriver(workers: int) {
    entry {
        var all_workers: set[Worker] = {};
        for (i in 0 ..< workers) {
            all_workers.add(new Worker());
        }
        new Coordinator(workers = all_workers, item = 21);
    }
}

machine RingDriver(size: int) {
    entry {
        var nodes: seq[Node] = [];
        for (i in 0 ..< size) {
            nodes.append(new Node());
        }
        for (i in 0 ..< size) {
            send nodes[i], eNext, nodes[(i + 1) % size];
        }
        send nodes[0], eToken, 1;
    }
}

test tcWorkers(n: int in [1, 3]) {
    system { Worker, Coordinator };
    main WorkersDriver(n);
    reachable finished: forall (c: Coordinator) :: c is Finished && c.results.size() == n;
}

test tcRing(n: int in [1, 3]) {
    system { Node };
    main RingDriver(n);
    reachable all_had_it: forall (node: Node) :: node.seen > 0;
}
