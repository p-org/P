//@ mode: check
//@ buffer: queue=bug(AssertionFailure), perSender=bug(AssertionFailure), bag=bug(AssertionFailure)
//@ engines: bugfinding, pex, pex+bfs, pex+exact
//@ verify-replay: true

// The condition reads past the end of the list as soon as the last item is gone.

machine Main {
    var items: seq[int];

    start state S {
        entry {
            items += (0, 7);
        }

        action take when items[0] == 7 {
            items -= 0;
        }
    }
}

test tc [main = Main]: { Main };
