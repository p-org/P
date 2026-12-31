//@ mode: compile-fail
//@ verify-lsp: true
// An axiom is a fact about constants and functions, so it holds for the whole run.

event eReq: int;

pure members(): set[Node];
pure isFull(n: Node): bool = n.load > 9;
pure anyFull(): bool = exists (n: Node) :: isFull(n);
pure next(n: Node): Node;
pure isPositive(x: int): bool = x > 0;
const limit: int;

machine Node {
    var load: int;

    start state Up {
        on eReq do (n) {
            load = n;
        }
    }
}

machine Main {
    start state S {
        entry {
            send new Node(), eReq, 1;
        }
    }
}

spec Count observes eReq {
    var count: int;

    start state S {
        on eReq do {
            count = count + 1;
        }
    }
}

axiom some: exists (n: Node) :: n in members();
axiom ring: forall (a: Node, b: Node) :: next(a) == next(b) ==> a == b;
axiom few: members().size() < limit;

axiom field: limit > 0 && forall (n: Node) :: n.load < limit; //~ ERROR E0455: an axiom cannot read the state of a machine
//~ HELP an axiom is about constants and `pure` functions; `init` says what holds at the start
axiom in_state: forall (n: Node) :: n is Up; //~ ERROR E0455: an axiom cannot read the state of a machine
axiom number: forall (n: Node) :: stateOf(n) == 0; //~ ERROR E0455: an axiom cannot read the state of a machine
axiom kind: forall (m: machine) :: m is Node; //~ ERROR E0455: an axiom cannot ask which machines exist
axiom spec_field: Count.count == 0; //~ ERROR E0455: an axiom cannot read the state of a spec
axiom spec_state: Count is S; //~ ERROR E0455: an axiom cannot read the state of a spec
axiom message: forall (e: eReq) :: sent e ==> e.payload > 0; //~ ERROR E0455: an axiom cannot ask about messages
axiom any_message: exists (e: event) :: e is eReq; //~ ERROR E0455: an axiom cannot ask about messages
axiom one_of_them: forall (n: Node, e: eReq) :: next(n) == n; //~ ERROR E0455: an axiom cannot ask about messages
axiom argument: forall (n: Node) :: isPositive(n.load); //~ ERROR E0455: an axiom cannot read the state of a machine
axiom inside: forall (n in members()) :: n.load == 0; //~ ERROR E0455: an axiom cannot read the state of a machine
axiom function: forall (n: Node) :: isFull(n); //~ ERROR E0455: an axiom cannot call 'isFull': it would read the state of a machine
axiom function_of_function: !anyFull(); //~ ERROR E0455: an axiom cannot call 'anyFull': it would call 'isFull'

test tc {
    system { Main, Node };
    main Main;
    check Count;
    define members() = {};
    define next(n) = n;
    define limit = 1;
}
