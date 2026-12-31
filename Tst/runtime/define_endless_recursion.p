//@ mode: check
//@ engines: bugfinding, pex, pex+dpor, pex+ample, pex+symmetry, pex+scalarset, pex+bfs, pex+iddfs, pex+exact
//@ expect: bug(AssertionFailure)
//@ expect-message: maximum call depth exceeded
event eGo;
pure f(n: int): int;
pure g(n: int): int;

machine Driver {
    var x: int;

    start state Init {
        entry {
            define f(n) = g(n); //~ BUG
            define g(n) = f(n + 1);
            x = 1;
            x = f(x);
        }
    }
}

test tc {
    system { Driver };
    main Driver;
}
