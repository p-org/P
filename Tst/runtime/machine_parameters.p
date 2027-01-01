//@ mode: check
//@ buffer: queue=pass, perSender=pass, bag=pass
//@ engines: bugfinding, pex, pex+bfs, pex+exact, pex+dpor, pex+symmetry, pex+scalarset

// Parameters keep their value in every state, and each machine has its own.

event eAsk: machine;
event eAnswer: (id: int, sum: int);
event eStop;

machine Worker(id: int, weights: map[int, int], parent: machine) {
    var asked: int;

    start state Working {
        on eAsk do (from: machine) {
            asked = asked + 1;
            send from, eAnswer, (id = id, sum = weights[id] + asked);
            if (asked == 2) {
                goto Done;
            }
        }
    }

    state Done {
        entry {
            assert parent != this && id in weights;
        }
        on eAsk do (from: machine) {
            send from, eAnswer, (id = id, sum = weights[id]);
        }
        on eStop do {
            raise halt;
        }
    }
}

machine Main {
    var answers: map[int, int];

    start state S {
        entry {
            var weights: map[int, int];
            var first: Worker;
            var second: Worker;
            weights[1] = 10;
            weights[2] = 20;
            first = new Worker(id = 1, weights = weights, parent = this);
            // The first worker has its own copy.
            weights[1] = 11;
            second = new Worker(weights = weights, parent = this, id = 2);
            send first, eAsk, this;
            send first, eAsk, this;
            send first, eAsk, this;
            send second, eAsk, this;
        }
        on eAnswer do (a: (id: int, sum: int)) {
            if (a.id == 1) {
                assert a.sum == 10 || a.sum == 11 || a.sum == 12;
            } else {
                assert a.id == 2 && a.sum == 21;
            }
            answers[a.id] = a.sum;
        }
    }
}

test tc {
  system { Main, Worker };
  main Main;
}
