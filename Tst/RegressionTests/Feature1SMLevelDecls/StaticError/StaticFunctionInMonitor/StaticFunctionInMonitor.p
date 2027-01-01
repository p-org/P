fun foo() {
	var x: machine;
	send x, e1;
}

event e1;

spec M observes e1 {
	
	start state Init {
		entry {
			foo();
		}

	}
}

machine Main {
	start state Init {
		entry {
			foo();
		}
	}
}

test X {
  system {Main};
  main Main;
  check M;
}