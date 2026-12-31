//@ mode: compile-fail
//@ verify-lsp: true

// A wrong annotation gives one error, and the rest of the machine is checked as usual.

event eWrite: int;

machine A [buffer = fifo] { //~ ERROR E0010: unknown buffer kind 'fifo'; it is `queue`, `perSender` or `bag`
    start state S {}
}

machine B [buffer = Bag] { //~ ERROR E0010: unknown buffer kind 'Bag'
    start state S {}
}

machine C [buffers = bag] { //~ ERROR E0010: the annotation of a machine is `[buffer = queue]`, `[buffer = perSender]` or `[buffer = bag]`
    start state S {}
}

machine D [bag] { //~ ERROR E0010: the annotation of a machine is `[buffer = queue]`, `[buffer = perSender]` or `[buffer = bag]`
    start state S {}
}

machine E [buffer = ] { //~ ERROR E0010: the annotation of a machine is `[buffer = queue]`, `[buffer = perSender]` or `[buffer = bag]`
    start state S {}
}

machine F [] { //~ ERROR E0010: the annotation of a machine is `[buffer = queue]`, `[buffer = perSender]` or `[buffer = bag]`
    start state S {}
}

machine G [buffer = bag, size = 3] { //~ ERROR E0010: the annotation of a machine is `[buffer = queue]`, `[buffer = perSender]` or `[buffer = bag]`
    start state S {}
}

machine H [buffer = bag { //~ ERROR E0010: the annotation of a machine is `[buffer = queue]`, `[buffer = perSender]` or `[buffer = bag]`
    start state S {}
}

spec Writes [buffer = bag] observes eWrite { //~ ERROR E0010: a spec has no buffer, because it sees each message as it is sent; remove the annotation
    start state S {
        on eWrite do (n: int) {}
    }
}

machine Main {
    start state S {}
}
