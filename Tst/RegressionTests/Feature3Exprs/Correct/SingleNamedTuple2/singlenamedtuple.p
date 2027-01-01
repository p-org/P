machine M(m: machine) {
        start state _ {
		entry {
		//entry (m: machine) {
		}
	}
}

machine Main {
	start state _ {
		entry {
			new M(m = this);
			//new M(this);
		}
	}
}