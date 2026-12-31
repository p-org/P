// A timer: `new Timer(this)` creates one, `StartTimer(timer);` starts it, and some time later its
// client gets an `eTimeOut`. Nobody knows when, so `p check` tries it at all times.

event eStartTimer;
event eCancelTimer;
// The payload is the timer that ran out. With only one timer, write `on eTimeOut do { .. }`.
event eTimeOut: Timer;

machine Timer(client: machine) [buffer = queue] {
    start state Stopped {
        on eStartTimer goto Running;
        ignore eCancelTimer;
    }

    state Running {
        // Fair: it runs out at some time, unless it is cancelled before.
        fair action runOut {
            send client, eTimeOut, this;
            goto Stopped;
        }
        on eCancelTimer goto Stopped;
        // It starts from the beginning. Without a clock, that is the same as going on.
        ignore eStartTimer;
    }
}

// Starts the timer. If it runs already, it starts from the beginning.
fun StartTimer(timer: Timer) {
    send timer, eStartTimer;
}

// Stops the timer. The client can still get an `eTimeOut` that is already on its way.
fun CancelTimer(timer: Timer) {
    send timer, eCancelTimer;
}
