//@ mode: check
//@ buffer: queue=pass, perSender=pass, bag=pass
//@ engines: pex, pex+dpor, pex+symmetry, pex+bfs, pex+exact

// 'choose(n)' is never above n or below 0, and 'choose(0)' is 0.

machine Main {
    start state Init {
        entry {
            var x: int;
            x = choose(3);
            assert x >= 0 && x <= 3;
            assert choose(0) == 0;
            assert choose(x) <= x;
        }
    }
}

test tcChooseRange {
  system { Main };
  main Main;
}
