// Only requests are answered, and each of them is at some point.
spec Answered observes eRequest, eAnswer {
    var open: set[Request];

    start cold state Idle {
        on eRequest do (request) {
            open.add(request);
            goto Waiting;
        }
        on eAnswer do (request) {
            assert false, f"{request} is not open";
        }
    }

    // `hot`: it must not stay here.
    hot state Waiting {
        on eRequest do (request) {
            open.add(request);
        }
        on eAnswer do (request) {
            assert request in open, f"{request} is not open";
            open.remove(request);
            if (open.isEmpty()) {
                goto Idle;
            }
        }
    }
}
