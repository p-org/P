//@ mode: conformance
//@ expect: pass
//@ engines: pex, rust-emit

// Removing a key or an element that is not there does nothing.

event eRemove: int;

machine Store {
    var m: map[int, string];
    var s: set[int];

    start state Ready {
        entry {
            m[1] = "one";
            s.add(1);
        }
        on eRemove do (k: int) {
            m.remove(k);
            s.remove(k);
            print f"{m} {s}";
            assert !(k in m) && !(k in s);
        }
    }
}

machine Main {
    start state S {
        entry {
            var store: machine;
            store = new Store();
            send store, eRemove, 7;
            send store, eRemove, 1;
            send store, eRemove, 1;
        }
    }
}

test tcRemove {
  system { Main, Store };
  main Main;
}
