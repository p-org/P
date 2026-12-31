//@ mode: check
//@ expect: bug(NullTarget)
//@ expect-message: null target
//@ buffer: queue=bug(NullTarget), perSender=bug(NullTarget), bag=bug(NullTarget)
//@ engines: bugfinding, pex, pex+bfs, pex+iddfs, pex+exact, pex+dpor, pex+ample, pex+symmetry, pex+scalarset

event eAsk;

machine Main {
    entry {
        send all {this, default(machine)}, eAsk;
    }
    on eAsk do {}
}

test tcNull { system { Main }; main Main; }
