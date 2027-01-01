machine Main {
  start state Init {
    entry {
      new M2(n=1, s="payload string");
    }
  }
}

machine M2(n: int, s: string) {
  start state Init {
    entry {
      assert n != 1, f"Expected param not equal to: 1, actual received: {n}";
      assert s != "payload string", f"Expected param not equal to: 'payload string', actual received: '{s}'";
    }
  }
}
