type tRecord;

machine Main(x: any) {
  start state S1 {
    entry{
      	var b: (res: bool, record: tRecord, rId: int);
    	var c: (bool, tRecord, int);
        b = c;
    }
  }
}
