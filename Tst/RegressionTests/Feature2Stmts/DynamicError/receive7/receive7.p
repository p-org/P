// This sample XYZs that a receive statement ignores the event handlers of the enclosing context.
event E;
event F;
event Unit;

machine Main {
	var x: int;
	start state Init {
		entry {
			var b: machine;
		    b = new B();
			send b, F;
		}
	}
}

machine B [buffer = queue] {
	start state Init {
		entry {
			raise Unit;
		}
		on Unit goto X;
	}
	
	state X {
		entry {
			receive {
				case E { }
				case idle { }
			}
		}
		on F goto X with { assert false; }
	}
}
