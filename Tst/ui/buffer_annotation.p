//@ mode: compile-pass
//@ verify-fmt: true
//@ verify-lsp: true

// `[buffer = ...]` after the name says which message a machine can take next.

event eWrite: int;
event eAck;

// One queue, in order of arrival.
machine Disk [buffer = queue] {
    start state S {
        on eWrite do (n: int) {}
    }
}

machine Server /* one queue for each sender */ [buffer = perSender] // like TCP
    receives eWrite;
    sends eAck;
{
    start state S {
        on eWrite do (n: int) {}
    }
}

machine Gossip [buffer=bag] {
    start state S {
        // Outside an annotation these words are ordinary names.
        entry {
            var buffer: int;
            var queue: seq[int];
            var bag: int;
            buffer = bag;
            queue.insert(0, buffer);
        }
        ignore eAck;
    }
}

machine Main {
    start state S {
        entry {
            new Disk();
            new Server();
            new Gossip();
        }
    }
}
