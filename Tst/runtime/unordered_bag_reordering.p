//@ mode: check
//@ buffer: queue=pass, bag=bug(AssertionFailure)
//@ verify-replay: true
//@ verify-shrink: true

event eFirst;
event eSecond;

machine Receiver {
    var sawFirst: bool;

    start state Wait {
        on eFirst do {
            sawFirst = true;
        }

        on eSecond do {
            assert sawFirst, "eSecond arrived before eFirst under unordered bag delivery";
        }
    }
}

machine Main {
    start state Boot {
        entry {
            var r: Receiver;
            r = new Receiver();
            send r, eFirst;
            send r, eSecond;
        }
    }
}

test tcBagReordering {
  system { Main, Receiver };
  main Main;
}
