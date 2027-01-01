//@ mode: check
//@ buffer: queue=pass, perSender=pass, bag=bug(Deadlock)
//@ expect-machine: Main
//@ verify-replay: true

// `halt` goes through the buffer like every other message. In a bag it can overtake `eWork`, and
// then `Main` waits for an answer that never comes.

event eWork: machine;
event eDone;

machine Worker {
    start state S {
        on eWork do (client: machine) {
            send client, eDone;
        }
    }
}

machine Main {
    start state S {
        entry {
            var w: machine;
            w = new Worker();
            send w, eWork, this;
            send w, halt;
            receive {
                case eDone {}
            }
        }
    }
}

test tc {
  system { Main, Worker };
  main Main;
}
