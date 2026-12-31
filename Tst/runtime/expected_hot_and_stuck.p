//@ mode: check
//@ expect: expected(LivenessViolation)
//@ expect-machine: Answered
//@ engines: bugfinding, pex, pex+dpor, pex+ample, pex+symmetry, pex+scalarset, pex+bfs, pex+iddfs, pex+exact
//@ verify-replay: true

// The run ends with a machine that waits in `receive` and with a hot spec. These are two bugs, and
// the test expects the one of the spec.
event eAsk: Client;
event eAnswer;

machine Client {
    start state Asking {
        entry {
            announce eAsk, this;
            receive {
                case eAnswer: {}
            }
        }
    }
}

machine Driver {
    start state Init {
        entry {
            var client = new Client();
            if (false) {
                send client, eAnswer;
            }
        }
    }
}

spec Answered observes eAsk, eAnswer {
    start state Quiet {
        on eAsk goto Asked;
        ignore eAnswer;
    }

    hot state Asked {
        on eAnswer goto Quiet;
        ignore eAsk;
    }
}

test tcAnswered {
    system { Client };
    main Driver;
    check Answered;
    expect violation Answered;
}
