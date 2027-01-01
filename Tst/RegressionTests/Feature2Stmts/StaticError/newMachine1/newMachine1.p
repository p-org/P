machine Main {
  start state Init {
    entry {
      new M2();
    }
  }
}

machine M2(payload: (n: int, s: string)) {
  start state Init {
    entry {
    }
  }
}
