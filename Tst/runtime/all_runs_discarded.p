//@ mode: check
//@ buffer: queue=discarded, perSender=discarded, bag=discarded
//@ engines: bugfinding, pex, pex+dpor, pex+ample, pex+symmetry, pex+scalarset, pex+bfs, pex+iddfs, pex+exact

// A false `assume` ends every run, so nothing was checked and the result is not a pass.

machine Main {
    start state Init {
        entry {
            assume $ && !$ && false;
            assert false, "never reached";
        }
    }
}

test tcPruned {
  system { Main };
  main Main;
}
