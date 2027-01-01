// Define custom types
type tLogEventEventPairs = (timestamp: int, key: int, eventNumber: int, status: string);
type tEntriesFinishedEventPairs = (timestamp: int, key: int);

// Define events
event eEventStartEventPairs : tLogEventEventPairs;
event eEventEndEventPairs : tLogEventEventPairs;
event eEntriesFinishedEventPairs : tEntriesFinishedEventPairs; // Updated event type

spec EventPairs observes eEventStartEventPairs, eEventEndEventPairs, eEntriesFinishedEventPairs {
    var eventStatus : map[int, map[int, string]]; // Nested map to track status by key and event number
    

    start state InitialState {
        on eEventStartEventPairs do ValidateStart;
        on eEventEndEventPairs do ValidateEnd;
        on eEntriesFinishedEventPairs do ValidateFinalCount;
    }

    fun ValidateStart(logEntry: tLogEventEventPairs) {
        var tempMap: map[int, string];

        if (!(logEntry.key in eventStatus)) {
            tempMap[logEntry.eventNumber] = "start";
            eventStatus[logEntry.key] = tempMap;
        }

        else {
            if (logEntry.eventNumber in eventStatus[logEntry.key]) {
                assert false, f"Invalid 'start' status for key {logEntry.key}, event {logEntry.eventNumber}. Current status: {eventStatus[logEntry.key][logEntry.eventNumber]}";
            }
            eventStatus[logEntry.key][logEntry.eventNumber] = "start";
        }
    }

    fun ValidateEnd(logEntry: tLogEventEventPairs) {
        if (!(logEntry.eventNumber in eventStatus[logEntry.key])) {
            assert false, f"Invalid 'end' status for key {logEntry.key}, event {logEntry.eventNumber}. Event not started";
        } else {
            assert eventStatus[logEntry.key][logEntry.eventNumber] == "start", f"Invalid 'end' status for key {logEntry.key}, event {logEntry.eventNumber}. Current status: {eventStatus[logEntry.key][logEntry.eventNumber]}";
            eventStatus[logEntry.key][logEntry.eventNumber] = "end";

        }
    }

    fun ValidateFinalCount(logEntry: tEntriesFinishedEventPairs) {
        if (logEntry.key in eventStatus) {
            for(i in eventStatus[logEntry.key].keys()) {
                assert eventStatus[logEntry.key][i] == "end", f"For key {logEntry.key}, event {i} has not ended. Current status: {eventStatus[logEntry.key][i]}";
            }
        }
    }
}
