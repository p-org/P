spec OnlyOneValueChosen observes eLearn {
    var chosenValue: int;
    var hasChosenValue: bool;

    start state Init {
        entry {
            hasChosenValue = false;
            chosenValue = 0;
            goto Monitoring;
        }
    }

    state Monitoring {
        on eLearn do CheckSingleValueChosen;
    }

    fun CheckSingleValueChosen(payload: tLearnPayload) {
        if (hasChosenValue) {
            assert chosenValue == payload.learnedValue,
                f"Safety violation: Multiple values chosen. Previously chosen: {chosenValue}, Now received: {payload.learnedValue}";
        } else {
            chosenValue = payload.learnedValue;
            hasChosenValue = true;
        }
    }
}