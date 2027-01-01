event Empty;
event a;
event b;
event c;
event d;
event e;


machine Main [buffer = queue] {
	var x: int;
	start state Init {
		entry {
			x = x + 1;
		}
		on a do foo;
		on b do {}
		on c goto xyz;
		on d goto xyz with {}
		on e goto xyz with bar;
		exit {}
	}
	
	fun foo() {
		x = x + 1;
	}

	fun bar () {
	
	}
	
	fun football (x : int) {
	
	}
	
	
	state xyz {
		on a, b goto xyz with nonExist;
		exit bar;
	}
}
