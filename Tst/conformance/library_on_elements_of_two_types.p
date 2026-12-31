//@ mode: conformance
//@ expect: pass
//@ engines: bugfinding, pex, pex+dpor, pex+ample, pex+symmetry, pex+scalarset, pex+bfs, pex+iddfs, pex+exact, rust-emit

// One side can have elements of a type that contains the type of the others.

event eGo: (ints: seq[int], more: set[int], mixed: seq[any], texts: seq[option[string]]);
event eMixed: seq[any];
event eNodes: seq[machine];
event eTexts: seq[option[string]];
event eSet: set[any];

machine Worker [buffer = queue] {
    var workers: seq[Worker];
    var others: seq[machine];
    var numbers: set[any];

    on eGo do (r) {
        workers = [this];
        others = [this];
        numbers = {"x", 1};
        send this, eMixed, r.ints + r.mixed;
        send this, eMixed, r.mixed + r.ints;
        send this, eMixed, r.mixed.slice(1, 2) + [1.5];
        send this, eNodes, workers + others;
        send this, eNodes, others + workers;
        send this, eTexts, r.texts.slice(1, r.texts.size()) + ["c", none];
        send this, eSet, numbers.union(r.more);
        send this, eSet, numbers.intersect(r.more);
        send this, eSet, numbers.difference(r.more);
        assert !numbers.isSubsetOf(r.more) && r.mixed.indexOf(1) == 1 && r.mixed.indexOf(true) == none;
        assert others.indexOf(workers[0]) == 0;
    }
    ignore eMixed, eNodes, eTexts, eSet;
}

machine Main {
    entry {
        send new Worker(), eGo, (ints = [2, 3], more = {1, 5}, mixed = ["b", 1], texts = ["a", none]);
    }
}

test tcLibrary {
    system { Main, Worker };
    main Main;
}
