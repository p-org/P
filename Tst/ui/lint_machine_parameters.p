//@ mode: lint
//@ verify-lsp: true

// `new` sets a parameter, so it is never a reference that nobody assigned.

event ePing;

machine Node(parent: machine, next: Node) {
    var other: machine;

    entry {
        send parent, ePing;
        send next, ePing;
        send other, ePing; //~ WARN L0104: machine reference 'other' is used in send without being initialized
    }
    ignore ePing;
}

machine Main {
    entry {
        new Node(this, default(Node));
    }
    ignore ePing;
}

test tc [main = Main]: { Main, Node };
