//@ mode: check
//@ expect: bug(AssertionFailure)
//@ expect-message: blue is wrong
//@ engines: bugfinding, pex, pex+dpor, pex+bfs

// The last case of a 'switch' that covers every value has no condition of its own.
enum Color { RED, GREEN, BLUE }

machine Main {
    entry {
        var color = choose({RED, GREEN, BLUE});
        switch (color) {
            case RED {}
            case GREEN {}
            case BLUE { assert false, "blue is wrong"; }
        }
    }
}

test tcSwitch {
    system { Main };
    main Main;
}
