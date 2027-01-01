machine Main(start_x: any) {
  var x: (a: int, a: float);
  start state Start { entry { goto S1, start_x; } }
  state S1 {
    entry (x: any){
      goto S1, (a = 10, b = 10);
    }
  }
}
