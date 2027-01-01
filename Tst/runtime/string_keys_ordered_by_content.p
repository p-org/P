//@ mode: check
//@ expect: pass
//@ buffer: queue=pass, perSender=pass, bag=pass
//@ engines: bugfinding, pex, pex+bfs, pex+dpor

// Sets and maps with string keys are ordered by the strings, not by which was used first.

machine Main {
    start state S {
        entry {
            var names: set[string];
            var ages: map[string, int];
            var pairs: set[(string, int)];
            names.add("pear");
            names.add("fig");
            names.add(f"{"ap"}{"ple"}");
            assert names[0] == "apple" && names[1] == "fig" && names[2] == "pear", "set order";
            ages["zoe"] = 1;
            ages["bob"] = 2;
            assert ages.keys()[0] == "bob" && ages.values()[0] == 2, "map order";
            pairs.add(("y", 1));
            pairs.add(("x", 2));
            assert pairs[0].0 == "x", "tuple order";
        }
    }
}

test tcStrings {
  system { Main };
  main Main;
}
