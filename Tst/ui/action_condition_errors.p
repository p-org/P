//@ mode: compile-fail
//@ verify-lsp: true

// `when` only reads the machine's own fields. So nothing but a step of the machine can make its
// actions possible or impossible, and looking at a condition changes nothing.

event eGo;
const top: int;

fun Coin(): bool {
    return $;
}

fun HiddenCoin(): bool {
    return Coin() || Coin();
}

fun Small(n: int): bool {
    var limit: int;
    limit = 10;
    return n < limit;
}

machine Main {
    var n: int;
    var other: machine;

    fun Count(): bool {
        n = n + 1;
        return n < 3;
    }

    fun Tell(): bool {
        send this, eGo;
        return true;
    }

    fun Wait(): bool {
        receive {
            case eGo: {}
        }
        return true;
    }

    fun Defines(): bool {
        define top = 3;
        return top == 3;
    }

    start state S {
        ignore eGo;

        action coin when $ {} //~ ERROR E0314: makes a choice
        action pick when choose(3) == n {} //~ ERROR E0314: makes a choice
        action hiddenCoin when HiddenCoin() {} //~ ERROR E0314: makes a choice
        action changes when Count() {} //~ ERROR E0314: changes the field 'n'
        action tells when Tell() {} //~ ERROR E0314: sends an event
        action defines when Defines() {} //~ ERROR E0314: defines something
        action makes when new Main() == other {} //~ ERROR E0314: creates a machine
        action waits when Wait() {} //~ ERROR E0314: waits for an event
        action oneSide when if (n > 1) true else $ {} //~ ERROR E0314: makes a choice
        action inText when f"{n} {$}" == "1 true" {} //~ ERROR E0314: makes a choice
        action inField when (x = n, y = 1) with (y = choose(2)).y == 1 {} //~ ERROR E0314: makes a choice

        action good when Small(n) && other == this {}
    }
}
