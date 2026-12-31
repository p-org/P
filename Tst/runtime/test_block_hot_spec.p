//@ mode: check
//@ expect: bug(LivenessViolation)
//@ expect-machine: Answers
//@ expect-state: Waiting
//@ expect-message: Answers(2)
//@ engines: bugfinding, pex, pex+bfs

// The second copy waits for one answer more than there are.

event eAnswer;

spec Answers(count: int) observes eAnswer {
    var seen: int;

    start hot state Waiting {
        on eAnswer do {
            seen = seen + 1;
            if (seen == count) {
                goto Done;
            }
        }
    }

    cold state Done {
        ignore eAnswer;
    }
}

machine Driver(answers: int) {
    entry {
        var i: int;
        while (i < answers) {
            announce eAnswer;
            i = i + 1;
        }
    }
}

test tcAnswers {
    system { Driver };
    main Driver(answers = 2);
    check Answers(1), Answers(2), Answers(3);
}
