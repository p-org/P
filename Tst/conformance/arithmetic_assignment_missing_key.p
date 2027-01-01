//@ mode: conformance
//@ expect: bug(AssertionFailure)
//@ engines: bugfinding, pex, rust-emit

// 'm[k] += e' reads 'm[k]' first, so the key must be there.

event eCount: string;

machine Counter {
    var counts: map[string, int];
    start state S {
        on eCount do (word: string) {
            if (word == "known") {
                counts[word] = 0;
            }
            counts[word] += 1;
        }
    }
}

machine Main {
    start state S {
        entry {
            var c = new Counter();
            send c, eCount, "known";
            send c, eCount, "new";
        }
    }
}

test tcMissing {
  system { Main, Counter };
  main Main;
}
