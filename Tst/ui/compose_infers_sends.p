//@ mode: compile-pass
//@ verify-lsp: true

// `compose` needs machines that send different events. What a machine without a `sends` list
// sends is found in its code. Everybody may send `halt`.

event ePing: machine;
event ePong;

machine Client {
    start state S {
        entry {
            var s: Server;
            s = new Server();
            send s, ePing, this;
        }
        on ePong do {
            send this, halt;
        }
    }
}

machine Server {
    start state S {
        on ePing do (from: machine) {
            send from, ePong;
            send this, halt;
        }
    }
}

module System = compose { Client }, { Server };

test tcComposed {
  system System;
  main Client;
}
