//@ mode: check
//@ expect: bug(AssertionFailure)
//@ expect-message: the test cannot compute the arguments of 'Few':
//@ engines: bugfinding, pex

event eGo: int;

fun Item(items: seq[int], i: int): int {
    return items[i];
}

spec Few(most: int) observes eGo {
    ignore eGo;
}

machine Driver {
    entry {
        announce eGo, 1;
    }
}

test tcFew {
    system { Driver };
    main Driver;
    check Few(Item(default(seq[int]), 0));
}
