//@ mode: compile-fail
//@ verify-lsp: true

// The compiler follows a constant event into the helper that sends it. The error is where the
// machine calls the helper, because another machine may use the same helper correctly.

event eAllowed;
event eOther;

fun sendTo(target: machine, e: event) {
    send target, e;
}

fun relay(target: machine, e: event) {
    sendTo(target, e);
}

fun sendOther(target: machine) {
    send target, eOther;
}

machine Quiet
sends eAllowed;
{
    start state S {
        entry (target: machine) {
            var e: event;
            sendTo(target, eAllowed);
            sendTo(target, eOther); //~ ERROR E0313: machine 'Quiet' sends event 'eOther' which is not in its sends list
            relay(target, eOther); //~ ERROR E0313
            sendOther(target); //~ ERROR E0313
            mine(target, eOther); //~ ERROR E0313
            sendTo(target, halt);
            // Not known here. The checker looks at it when the program runs.
            e = eOther;
            sendTo(target, e);
        }
    }

    fun mine(target: machine, e: event) {
        send target, e;
    }
}

machine Loud {
    start state S {
        entry (target: machine) {
            relay(target, eOther);
            sendOther(target);
        }
    }
}
