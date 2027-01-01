//@ mode: check
//@ buffer: queue=pass, perSender=pass, bag=bug(LivenessViolation)
//@ engines: pex, pex+exact, pex+symmetry
//@ verify-replay: false
//@ verify-shrink: false

// The server serves one request after each `eReset`. If `eAsk` overtakes `eReset`, it is refused
// and the client starts again, which can go on forever although every message arrives.

event eReset;
event eAsk: machine;
event eAnswer;
event eRefused;

spec Answered observes eAnswer {
    start hot state Waiting {
        on eAnswer goto Done;
    }
    cold state Done {
        ignore eAnswer;
    }
}

machine Server {
    start state Closed {
        on eReset goto Open;
        on eAsk do (client: machine) {
            // The reset that belongs to this request still has to come.
            receive {
                case eReset {}
            }
            send client, eRefused;
        }
    }
    state Open {
        on eAsk do (client: machine) {
            send client, eAnswer;
        }
    }
}

machine Main {
    var server: machine;

    start state Asking {
        entry {
            server = new Server();
            Ask();
        }
        on eRefused do {
            Ask();
        }
        ignore eAnswer;
    }

    fun Ask() {
        send server, eReset;
        send server, eAsk, this;
    }
}

test tc {
  system { Main, Server };
  main Main;
  check Answered;
}
