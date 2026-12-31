//@ mode: compile-pass
//@ verify-fmt: true
//@ verify-lsp: true

// `all` is a word like any other wherever it cannot begin a `send all`.
event all: int;
event eList: (all: seq[int]);

type tAll = (all: machine);

machine Main {
    var many: seq[machine];

    entry {
        many = [this];
        send this, all, 1;
        send all many, all, 2;
        Loop(many, many);
        One(this);
        Record((all = this,));
    }

    on all do (n) {}
    on eList do (list) {}

    fun Loop(all: seq[machine], other: seq[machine]) {
        send all[0], eList, (all = [1],);
        send all[sizeof(all) - 1], eList, (all = [],);
        send all [all[0], other[0]], eList, (all = [2, 3],);
        send all all, eList, (all = [1],);
    }

    fun One(all: machine) {
        send all, eList, (all = [4],);
    }

    fun Record(all: tAll) {
        send all.all, eList, (all = [5],);
    }
}

machine Caller {
    entry {
        send all(this), eList, (all = [],);
        send all (All()), eList, (all = [],);
    }

    on eList do (list) {}

    fun all(target: machine): machine {
        return target;
    }

    fun All(): set[machine] {
        return {this};
    }
}
