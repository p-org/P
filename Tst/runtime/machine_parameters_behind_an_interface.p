//@ mode: check
//@ buffer: queue=pass, perSender=pass, bag=pass
//@ engines: bugfinding, pex

// Code that knows only the interface gives all the parameters as one named tuple.

type Args = (id: int, parent: machine);

event eId: int;

interface INode(Args);

machine Node(id: int, parent: machine) {
    start state S {
        entry {
            send parent, eId, id;
        }
    }
}

machine Main {
    var sum: int;

    start state S {
        entry {
            var args: Args;
            args = (id = 1, parent = this);
            new INode(args);
            new INode((id = 2, parent = this));
        }
        on eId do (id: int) {
            sum = sum + id;
            assert sum <= 3;
        }
    }
}

test tc {
  system { Main, Node -> INode };
  main Main;
}
