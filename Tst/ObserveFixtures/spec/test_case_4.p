// Define types
type tLogEntryIncreasingInt = (timestamp: int, key: int, value: int);

// Define events
event eNewIncreasingInt : tLogEntryIncreasingInt;

spec IncreasingInts observes eNewIncreasingInt {

  var highestValues : map[int, int];  // Store the highest value read from logs for each key

  start state InitialState {
    on eNewIncreasingInt do UpdateIntegers;
  }

  fun UpdateIntegers(logEntry: tLogEntryIncreasingInt) {
    var newKey : int;
    var newValue : int;

    newKey = logEntry.key;
    newValue = logEntry.value;

    if (!(newKey in highestValues)) {  // If the key is not found in our map
      highestValues[newKey] = newValue;
    } else {
      if (newValue <= highestValues[newKey]) {
        assert false, f"Validation failed for key {newKey}! newValue: {newValue}, highestValue: {highestValues[newKey]}";
      } else {
        highestValues[newKey] = newValue;
      }
    }
  }
}
