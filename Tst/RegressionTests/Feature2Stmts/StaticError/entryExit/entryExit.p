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
			if($)
				x = x + 1;
	}

	fun bar () {
		if($)
			x = x + 1;
	}
	state xyz {
		entry foo;
		exit bar;
	}
	
	state s2 {
		entry {
			if($)
				x = x + 1;
		}
	
	}
	
}

machine xx [buffer = queue] {
	var x : int;
	fun foo (){
		if($)
			x = x + 1;
	}
	
	fun bar (){
		if($)
		{
			x = x + 1;
		}
	}
	
	start state init {
		entry bar;
		exit {
			if($)
				x = x + 1;
		}
		
		on idle goto init with {
			if($)
			{
				x = x + 1;
			}
		}
	}

}
event dummy;

spec announceMe observes dummy {
	var x : int;
	
	start state init {
		entry {
			if($$)
			{
				x = x + 1;
			}
		}
	}
	
	fun foo () {
		if($) {
			x = x + 1;
		}
	}
	
	fun bar () {
		if($)
			x = x + 1;
	}
	
}

