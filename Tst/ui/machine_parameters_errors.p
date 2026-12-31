//@ mode: compile-fail
//@ verify-lsp: true

event eGo: int;

machine Node(id: int, parent: machine, tags: map[int, int]) {
    var n: int;

    start state S {
        entry {
            id = 2; //~ ERROR E0206: 'id' is a parameter of machine 'Node', and a parameter never changes
            tags[1] = 2; //~ ERROR E0206: 'tags' is a parameter
            tags += (3, 4); //~ ERROR E0206: 'tags' is a parameter
            tags -= 3; //~ ERROR E0206: 'tags' is a parameter
            n = id;
            foreach (id in keys(tags)) { //~ ERROR E0206: 'id' is a parameter
                n = 1;
            }
        }
    }

    fun Set() {
        id = 3; //~ ERROR E0206: 'id' is a parameter
    }
}

machine Twice(a: int, a: int) { //~ ERROR E0101
    var b: int;
    var a: bool; //~ ERROR E0101

    start state S {}
}

machine Both(a: int) {
    start state S {
        entry (b: int) {} //~ ERROR E0305: machine 'Both' has parameters, so the entry code of its start state takes none
    }
}

machine Plain {
    start state S {
        entry (x: int) {}
    }
}

machine Main {
    entry {
        new Node(1, this); //~ ERROR E0202: no value for 'tags' of machine 'Node'
        new Node(); //~ ERROR E0202: no value for 'id', 'parent', 'tags' of machine 'Node'
        new Node(1, this, default(map[int, int]), 4); //~ ERROR E0202: incorrect argument count: expected 3, found 4
        new Node(true, this, default(map[int, int])); //~ ERROR E0201
        new Node((id = 1, parent = this, tags = default(map[int, int]))); //~ ERROR E0202: no value for 'parent', 'tags'
        new Node(id = 1, parent = this); //~ ERROR E0202: no value for 'tags'
        new Node(ids = 1, parent = this, tags = default(map[int, int])); //~ ERROR E0102: machine 'Node' has no parameter 'ids'
        new Node(id = 1, id = 2, parent = this, tags = default(map[int, int])); //~ ERROR E0101: 'id' is given twice
        new Node(parent = this, id = 1, tags = 3); //~ ERROR E0201
        new Node(parent = this, id = Next(), tags = default(map[int, int])); //~ ERROR E0213: these arguments are not in the order of the parameters
        new Node(parent = new Plain(1), id = 1, tags = default(map[int, int])); //~ ERROR E0213
        new Plain(x = 1); //~ ERROR E0202: 'Plain' has no parameters, so its argument has no name
        new Plain(1);
    }

    fun Next(): int {
        return 1;
    }
}
