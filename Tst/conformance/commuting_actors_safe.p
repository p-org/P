//@ mode: conformance
//@ buffer: queue=pass, perSender=pass, bag=pass
//@ engines: pex, pex+dpor, pex+scalarset
//@ verify-fmt: true
//@ verify-lsp: true

event eReading: int;

machine Aggregator {
    var count: int;
    var total: int;

    start state Collecting {
        on eReading do (v: int) {
            count = count + 1;
            total = total + v;
            assert count <= 4, "received more readings than sent";
            assert total <= 6, "sum exceeded commutative bound";
        }
    }
}

machine Sensor {
    var agg: Aggregator;

    start state SendReadings {
        entry (a: Aggregator) {
            agg = a;
            send agg, eReading, 1;
            send agg, eReading, 2;
            goto Done;
        }
    }

    state Done {}
}

machine Main {
    start state Boot {
        entry {
            var a: Aggregator;
            a = new Aggregator();
            new Sensor(a);
            new Sensor(a);
        }
    }
}

test tcCommutingActors [main=Main]: { Main, Aggregator, Sensor };
