type T = (source: machine);
//type T = machine;

event E: T;

machine M(m: machine) {
        start state _ {
		entry {
			send m, E, (source = this, );
			//send m, E, this;
		}
	}
}

machine Main [buffer = queue] {
	start state _ {
		ignore E;

		entry {
			new M(this);
		}
	}
}