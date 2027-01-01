spec OnlyOneValueChosen observes eLearn {
    var chosenValue: int;

    start state Init {
        entry {
            chosenValue = -1;
        }

        on eLearn do (payload: tLearnPayload) {
            assert(payload.learnedValue != -1);
            if (chosenValue != -1) {
                assert chosenValue == payload.learnedValue,
                    f"Safety violation: previously chose {chosenValue} but now learning {payload.learnedValue}";
            }
            chosenValue = payload.learnedValue;
        }
    }
}