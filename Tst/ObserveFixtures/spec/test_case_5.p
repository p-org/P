// Define types
type tLogEntryAlternatingInt = (timestamp: int, key: int, value: int);

// Define events
event eNewAlternatingInt : tLogEntryAlternatingInt;

spec AlternatingInts observes eNewAlternatingInt {
  var expectedValues: map[int, int];

  start state InitialState {
    on eNewAlternatingInt do CheckAlternatingIntegers;
  }

  fun CheckAlternatingIntegers(logEntry: tLogEntryAlternatingInt) {
    var newKey : int;
    var newValue : int;
    var expectedVal: int;

    newKey = logEntry.key;
    newValue = logEntry.value;

    if(!(newKey in expectedValues)) {
        expectedValues[newKey] = newValue;
    }

    expectedVal = expectedValues[newKey];

    if(expectedValues[newKey] == 0) {
      expectedValues[newKey] = 1;
    } else {
      expectedValues[newKey] = 0;
    }
    
    if(newValue != expectedVal) {
      assert false,
        f"Validation failed for key {newKey}! newValue: {newValue}, expectedValue: {expectedVal}";
    }
  }
}
