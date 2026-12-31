//@ mode: compile-pass
//@ verify-fmt: true
//@ verify-lsp: true

// Constants can use each other in any order.
const QUORUM = NODES.size() / 2 + 1;
const N: int = 3;
const NODES: set[int] = {1, N, N, 2 * N + 1};
const START = Color.GREEN;
const LAST: Color = BLUE;
const EMPTY: seq[int] = [];
const POINT = (x = N, y = -N);
const NAMES: map[int, string] = {1: "one", N: "three",};
const SCALE = -2.5;
const IS_FAST = true;
const LEFT = (10 - 2) % 5 * -1;
const STOP: event = eStop;
const HEIGHT = POINT.x + 1;

enum Color { RED, GREEN, BLUE }

event eGo: int;
event eStop;

machine M(limit: int) {
    var count: int = 2 * N;
    var color: Color = START;
    var sizes: seq[int] = [N, sizeof(NODES), NAMES.size()];

    entry {
        if (limit > N) {
            send this, eGo, N;
        }
        raise STOP;
    }
    on eGo do (x) {
        for (i in 0 ..< N) {
            count += x + QUORUM + LEFT;
        }
    }
    ignore eStop;
}

fun Major(n: int): bool {
    return n >= QUORUM && IS_FAST;
}

test tcAssumed where (IS_FAST && N == 3) {
    system { M };
    main M(N);
}

test tcConstants(n: int in [1, N], fast: bool in [IS_FAST, false]) where (n < N || fast == IS_FAST) {
    system { M };
    main M(n + N);
}
