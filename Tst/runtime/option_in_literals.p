//@ mode: check
//@ expect: pass
//@ engines: bugfinding, pex, pex+exact

// `none`, 0, "" and `false` are four different elements and keys.

const ALL: set[option[int]] = {none, 0, 1};

machine Main {
    entry {
        var names: map[option[int], string] = {none: "n", 0: "z"};
        var texts: set[option[string]] = {none, ""};
        var flags: seq[option[bool]] = [none, false];
        assert names.size() == 2 && names[none] == "n" && names[0] == "z";
        assert texts.size() == 2 && ALL.size() == 3 && none in ALL && 0 in ALL;
        assert flags[0] != flags[1] && flags[0] == none && flags[1] == false;
    }
}

test tcLiterals { system { Main }; main Main; }
