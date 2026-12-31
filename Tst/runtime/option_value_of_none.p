//@ mode: check
//@ expect: bug(AssertionFailure)
//@ expect-message: the option is empty
//@ verify-replay: true
//@ engines: bugfinding, pex, pex+bfs, pex+iddfs, pex+exact, pex+dpor, pex+ample, pex+symmetry, pex+scalarset

// `x.value()` is an error if there is nothing in the option, also where nothing uses the value.

machine Main {
    var x: option[machine];

    start state S {
        entry {
            var m = x.value();
        }
    }
}

test tcEmpty { system { Main }; main Main; }
