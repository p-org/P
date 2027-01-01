
event E;

machine Main {
	var vAny: any;
	var vEvent: event;
	var vInt: int;
	var s:string;
	var t:string;
	var v:string;
	
	start state S
	{
       entry
	    { 	
		vAny = 1;
		s = "h";
		t = s + "f";
		assert "hf"==t;
		v = f"a{s}l{"l"}";
		assert v == "ahll";
		
	    }
	}
}
