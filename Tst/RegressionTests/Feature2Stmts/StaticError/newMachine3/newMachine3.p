
machine Main {
  start state Init {
    entry {
      new M2(n="payload string", s=1);
    }
  }
}

machine M2(n: int, s: string) {
  start state Init {
    entry {
    }
  }
}
