//@ mode: compile-pass
//@ verify-fmt: true
//@ verify-lsp: true

// Any word can be the name of a field. A tuple with one field needs no comma, and lists can end
// with one.
type tWords = (type: int, state: string, on: bool, event: seq[int], in: int, default: int,);
type tOne = (value: int);

enum Color { RED, GREEN, };

event eWords: tWords;
event eOne: (machine: machine);

spec Seen observes eWords, eOne {
    on eWords do (w) {
        assert w.type == 1 && w.on;
    };
    ignore eOne;
};

machine M {
    var words: tWords;
    var one: tOne;
    var member: set[int];

    start state S {
        entry {
            words = (type = 1, state = "a", on = true, event = [1, 2,], in = 2, default = 3,);
            words.type = words.in - 1;
            words.event[0] = words.default;
            one = (value = 3);
            one.value += 1;
            assert 3 !in member && one.value !in {1, 2,} && !(4 in member);
            if (one.value !in words.event) {
                send this, eWords, words;
            };
            while (words.in < 5) { words.in += 1; };
            Send((machine = this));
        };
        on eWords do (w) {
            assert w.event == [3, 2] && w.state == "a";
        };
        on eOne do (o) {
            assert o.machine == this;
        };
        exit {};
    };

    fun Send(o: (machine: machine)) {
        send this, eOne, o;
    };
};

fun Free(): int {
    { ; };
    return 1;
};

test tcSmall {
    system { M };
    main M;
    check Seen;
};
