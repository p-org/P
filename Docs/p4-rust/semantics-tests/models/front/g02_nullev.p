event f;
machine Main { var ev: event; start state S { entry { send this, ev; } on f do { } } }
test tc [main=Main]: {Main};
