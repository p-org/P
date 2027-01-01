//@ mode: check
//@ expect: pass
//@ engines: bugfinding, pex

// Every run of a parameterised test uses values from its lists that the `assume` allows.

const n: int;
const m: int;
const strict: bool;

machine Main {
    start state Init {
        entry {
            assert n == 1 || n == -2;
            assert m == 3 || m == 4;
            assert n + m < 5;
        }
    }
}

machine Strict {
    start state Init {
        entry {
            assert strict;
        }
    }
}

test tcAll(n_value: int in [1, -2], m_value: int in [3, 4]) where n_value + m_value < 5 {
  system { Main };
  main Main;
  define n = n_value;
  define m = m_value;
}
test tcOneWise(n_value: int in [1, -2], m_value: int in [3]) cover 1 {
  system { Main };
  main Main;
  define n = n_value;
  define m = m_value;
}
// Strict does not read n and m, and Main does not read strict.
test tcStrict(strict_value: bool in [true]) {
  system { Strict };
  main Strict;
  define strict = strict_value;
}
