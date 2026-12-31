// Which client asks, and the number of its request.
type Request = (from: Client, number: int);

event eRequest: Request;
event eAnswer: Request;

// Answers each request.
machine Server {
    start state Serving {
        on eRequest do (request) {
            send request.from, eAnswer, request;
        }
    }
}
