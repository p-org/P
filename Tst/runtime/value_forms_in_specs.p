//@ mode: check
//@ expect: pass
//@ engines: bugfinding, pex, pex+dpor, observe

// The checker and the compiled spec compute the same values.
enum Color { RED, GREEN }

type tVote = (id: int, color: Color, weights: seq[int]);

const FIRST: tVote = (id = 1, color = GREEN, weights = [1, 2]);

event eVote: tVote;
event eText: string;

spec Votes(limit: int) observes eVote, eText {
    var last: tVote;
    var greens: int;
    var texts: seq[string];

    on eVote do (v) {
        // The other side would be an error, as 'weights' can be empty.
        var weight = if (v.weights.size() > 0) v.weights[0] else 0;
        last = if (v.id > last.id) v else last with (id = last.id + 1, weights = [weight]);
        greens += if (last.color == GREEN) 1 else 0;
        texts.append(f"{last.id}{if (weight == 0) " no weight" else f"/{weight}"}");
        assert last.id <= limit, f"{last} is over {limit}";
    }
    on eText do (text) {
        assert text == f"{texts} {greens} { {last.color} }", f"{text}, {texts} {greens}";
    }
}

machine Main {
    entry {
        announce eVote, FIRST;
        announce eVote, FIRST;
        announce eVote, FIRST with (id = 4, color = RED, weights = []);
        announce eText, "[1/1, 2/1, 4 no weight] 2 {RED}";
    }
}

test tcVotes {
    system { Main };
    main Main;
    check Votes(4);
}
