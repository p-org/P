//@ mode: check
//@ flags: --invariants
//@ engines: bugfinding, pex, pex+dpor, pex+ample, pex+symmetry, pex+scalarset, pex+bfs, pex+iddfs, pex+exact
//@ buffer: queue=not-reached, perSender=not-reached, bag=pass
//@ expect-property: reachable overtaken:
// Only in a bag can the second message of a sender be taken before the first.
event eGo: int;
machine N { start state S { ignore eGo; } }
machine Main { start state S { entry { var n: N = new N(); send n, eGo, 1; send n, eGo, 2; } } }
reachable overtaken: exists (a: eGo, b: eGo) :: a before b && received b && inflight a;
test tc { system { Main, N }; main Main; }
