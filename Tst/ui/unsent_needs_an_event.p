//@ mode: compile-fail
// `unsent e` is about one event, like `sent e`. `unsent` is a name everywhere else.
event eGo: int;

machine M {
    var unsent: int;
    start state S {
        on eGo do (n: int) {
            unsent = n;
        }
    }
}

invariant ok: forall (e: eGo) :: unsent e ==> e.payload == 1;
invariant bad: forall (m: M) :: unsent m; //~ ERROR E0451
