//@ mode: check
//@ buffer: queue=pass, perSender=pass, bag=pass
//@ engines: bugfinding, pex, pex+bfs, pex+exact, pex+symmetry
//@ verify-fmt: true

// Literals, methods, loops and declarations in the arguments of machines, drivers and specs, in
// actions, and in handlers outside a state.

event eWork: (id: int, parts: seq[int]);
event eDone: (id: int, sum: int);
event eStop;

machine Worker(owner: machine, weights: map[int, int]) {
    var done: set[int] = {};

    on eWork do (work: (id: int, parts: seq[int])) {
        var sum = 0;
        for (p in work.parts) {
            sum += p * weights.get(p, 1);
        }
        done.add(work.id);
        send owner, eDone, (id = work.id, sum = sum);
    }
    on eStop do {
        assert done.size() <= 3;
        raise halt;
    }
}

machine Driver(jobs: seq[seq[int]], workers: set[int]) {
    var open: map[int, seq[int]] = {};
    var idle: seq[Worker] = [];
    var finished: seq[int] = [];

    start state Working {
        entry {
            for (w in workers) {
                idle.append(new Worker(weights = {1: 10, 2: w}, owner = this));
            }
            for (i in 0 ..< jobs.size()) {
                open.insertNew(i, jobs[i]);
            }
        }
        fair action give when !open.isEmpty() && !idle.isEmpty() {
            var id = open.keys().size() - 1;
            var worker = idle.popFront();
            send worker, eWork, (id = id, parts = open[id]);
            open.remove(id);
            idle.append(worker);
        }
        on eDone do (d: (id: int, sum: int)) {
            finished.append(d.id);
            if (finished.size() == jobs.size()) {
                for (w in idle) {
                    send w, eStop;
                }
            }
        }
    }
}

spec Sums(allowed: map[int, set[int]], first: seq[int]) observes eDone {
    var seen: seq[int] = [];

    on eDone do (d: (id: int, sum: int)) {
        assert allowed[d.id].contains(d.sum), format("{0} gives {1}", d.id, d.sum);
        assert !seen.contains(d.id) && first == [-1];
        seen.append(d.id);
    }
}

test tcTwo(extra: int in [3, 4]) {
    system { Driver, Worker };
    main Driver(workers = {5, 6}, jobs = [[1, 2], [extra], []]);
    check Sums({0: {20, 22}, 1: {extra}, 2: {0}}, [-1]);
}
