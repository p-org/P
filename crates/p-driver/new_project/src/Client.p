// Sends requests to a server, the next one when it has the answer to the last one.
machine Client(server: Server, requests: int) {
    var number: int;

    start state Asking {
        entry {
            ask();
        }
        on eAnswer do (answer) {
            if (answer.number < requests) {
                ask();
            }
        }
    }

    fun ask() {
        number += 1;
        send server, eRequest, (from = this, number = number);
    }
}
